# Distribution size and latency

[Japanese](distribution-size.ja.md)

<a id="linux-size-followup"></a>

## Next native Linux size investigation (v0.2.4 baseline, 2026-12-06)

The limits below are those of 2026-12-06; they were raised on 2026-12-19 ([AGENTS.md](../AGENTS.md)). Start with Linux amd64. The executable in the published deb is **2,823,768 B**. Recovering **123,768 B** would bring it back to the **2,700,000 B** maintenance guideline. Both Linux architectures have a **3,000,000 B** hard limit before compression. The amd64 package has 176,232 B of headroom, and arm64 has 231,016 B. [Six published releases and package boundary tests](benchmarks.md#published-size-gap)

For the same source, the M1 cross-build and the native Linux benchmark build differed by about 209 kB. Run the next comparison on a native x86-64 Linux host (packaging CI uses `ubuntu-24.04`). On the same machine, build the baseline and the candidate with the generic CPU setting used for the deb and fresh PGO training for each build. Run these commands in each checkout to record whole-file and `.text` bytes. [Package build configuration](../.github/workflows/packages.yml)

```sh
binary=$(env -u TONARI_PGO_PROFILE TONARI_AMD64_BASELINE=generic tools/build-release.sh)
wc -c < "$binary"
size -A -d "$binary" | awk '$1 == ".text" {print $2}'
```

Use the native size benchmark to generate linker maps and compare the largest symbols. Inspect their disassembly for repeated instruction sequences. [Linker-map build and comparison](../tools/ci/release-size-build.sh)

Interleave baseline and candidate timings for login startup, key-to-display latency, completion, history and the script paths that exercise the change. Build the selected candidate on native arm64 with its distribution settings as well, then check the final size of `/usr/libexec/tonari/bash` extracted from each deb.

## Distribution bytes

The reference is the shipping release at `b55dcac`. The integrated runtime is `c85249a`. The historical release at `0bf6aa0` uses the same target, toolchain, build script and release profile. The measurements below are complete files and on-disk section ranges. Zero-fill virtual memory costs no file bytes. Mach-O segment alignment and code signatures can absorb a text reduction or amplify it by a page. Earlier growth was concentrated in machine code. The size reductions below come from the integrated implementation with the shipping compiler and linker settings.

| Bytes | M1 0bf6aa0 | M1 b55dcac | M1 final | Δ | Linux 0bf6aa0 | Linux b55dcac | Linux final | Δ |
|---|---|---|---|---|---|---|---|---|
| Whole file | 1,765,104 | 2,294,992 | 2,162,816 | -132,176 | 2,410,200 | 2,999,288 | 2,856,888 | -142,400 |
| __text / .text | 1,620,144 | 2,108,024 | 1,976,312 | -131,712 | 2,189,442 | 2,735,778 | 2,593,714 | -142,064 |
| Read-only constants and strings | 54,426 | 85,335 | 85,463 | +128 | 191,894 | 230,646 | 230,134 | -512 |
| Relocated read-only data | 18,864 | 21,872 | 22,152 | +280 | 19,368 | 22,376 | 22,568 | +192 |
| Other file-backed sections | 8,608 | 21,184 | 20,976 | -208 | 7,247 | 8,271 | 8,239 | -32 |
| Headers | 1,816 | 1,976 | 1,976 | +0 | 2,160 | 2,160 | 2,160 | +0 |
| __LINKEDIT | 28,400 | 34,000 | 32,896 | -1,104 | 0 | 0 | 0 | +0 |
| Padding and gaps | 32,846 | 22,601 | 23,041 | +440 | 89 | 57 | 73 | +16 |

Rust nightly `2026-11-20`, release `-O2`, one codegen unit and fat LTO throughout. macOS is native Apple M1. Linux is native x86-64 static musl PIE. Linux SHA-256 was identical across benchmark hosts for the unchanged baseline. The hosted macOS runner uses a different Apple linker and SDK. Its within-run median comparisons and raw Mach-O partitions are also available. The local Apple binary links only libSystem. The Linux binary has no dynamic interpreter or shared library dependency. [Linux baseline](https://github.com/sanohiro/tonari-shell/actions/runs/46234795975) · [Integrated native run](https://github.com/sanohiro/tonari-shell/actions/runs/46245631982)

## Attribution before changes

| Module | M1 baseline | Since old | Linux baseline | Since old |
|---|---|---|---|---|
| session | 281,196 | +59,028 | 351,065 | +66,221 |
| input | 72,348 | +45,356 | 56,307 | +25,474 |
| execute | 189,504 | +42,428 | 246,362 | +54,252 |
| parser | 180,460 | +40,432 | 219,370 | +54,813 |
| pattern | 121,188 | +38,996 | 133,039 | +42,119 |
| editor | 137,872 | +33,644 | 175,052 | +50,263 |
| arithmetic | 42,076 | +27,288 | 49,552 | +32,337 |
| word | 98,608 | +26,636 | 121,722 | +30,948 |
| interactive | 24,560 | +23,808 | 20,764 | +19,556 |
| jobs | 42,724 | +20,452 | 64,513 | +30,688 |
| complete | 73,536 | +19,568 | 107,749 | +25,998 |
| history | 98,316 | +14,960 | 120,384 | +19,680 |

The mapping assigns bytes to the symbol left after fat LTO. Inlined callees therefore count towards their surviving caller. The largest single Mac symbols were builtin dispatch (34,056 B), the editor read loop (28,768 B), and the lexer (26,616 B). Functions that changed names or inlining boundaries can look entirely new in a map. The individual builds below establish the actual effect. In the read-only data, three arrays from the locked Unicode grapheme implementation accounted for 24,480 of the 28,408 added `__TEXT,__const` bytes. Compact unwind information grew by 11,136 bytes.

## Isolated production builds

Each row gives the change in machine code and total file bytes against b55dcac on the same hosted runner. Physical and hosted Apple results have the same text sizes for the checked builds. Rows represent separate experiments. Compiler placement and alignment prevent addition of the row deltas. The paste and physical reader fixes are included in the integrated totals.

| Experiment | Mac Δ __text | Mac Δ file | Linux Δ .text | Linux Δ file | Decision | Build |
|---|---|---|---|---|---|---|
| Compound input scanner | -37,568 | -49,536 | -16,880 | -16,736 | Adopted | [397c220](https://github.com/sanohiro/tonari-shell/actions/runs/46235279232) |
| Subscript scanner and alias scope | -9,408 | -16,496 | -12,512 | -12,448 | Adopted | [a8e545f](https://github.com/sanohiro/tonari-shell/actions/runs/46235544136) |
| Command-line parsing for both invocation paths | -6,336 | -16,496 | -7,696 | -7,712 | Adopted | [8b8631b](https://github.com/sanohiro/tonari-shell/actions/runs/46235285407) |
| Live command/type listing and captured output | -3,776 | +0 | -7,376 | -7,488 | Adopted | [8d6c6bb](https://github.com/sanohiro/tonari-shell/actions/runs/46235285407) |
| Side-effect-free printf format eligibility | -64 | +0 | -96 | -96 | Adopted | [170e72b](https://github.com/sanohiro/tonari-shell/actions/runs/46235394180) |
| Trace prefix and write | -3,904 | +0 | -5,520 | -5,504 | Adopted | [38aef5f](https://github.com/sanohiro/tonari-shell/actions/runs/46235398688) |
| Bulk record reader and array store callback | -2,304 | +16 | -2,480 | -2,464 | Adopted | [736d129](https://github.com/sanohiro/tonari-shell/actions/runs/46235398688) |
| Extended pattern parser and memoized matcher | -12,096 | -16,528 | -15,504 | -15,488 | Adopted | [f8a0525](https://github.com/sanohiro/tonari-shell/actions/runs/46235870727) |
| macOS serial and worker glob sort | -5,376 | -16,528 | +0 | +0 | Adopted | [151f0ff](https://github.com/sanohiro/tonari-shell/actions/runs/46235291961) |
| Paste decoder and interrupted key handling | -8,320 | -16,512 | -11,280 | -11,264 | Adopted | [c50fbe8](https://github.com/sanohiro/tonari-shell/actions/runs/46235291961) |
| History picker scan | -4,736 | -16,512 | -3,984 | -3,968 | Adopted | [eeeb437](https://github.com/sanohiro/tonari-shell/actions/runs/46235549102) |
| Signal ordering for completion and builtins | -4,096 | -16 | -7,904 | -7,968 | Adopted | [35f9aa6](https://github.com/sanohiro/tonari-shell/actions/runs/46235549102) |
| Sort borrowed completion words | -12,864 | -16,528 | -15,808 | -15,808 | Adopted | [28ff95d](https://github.com/sanohiro/tonari-shell/actions/runs/46235654961) |
| Job marker iteration and finished-process scans | -3,072 | +0 | -7,616 | -7,616 | Adopted | [68bb746](https://github.com/sanohiro/tonari-shell/actions/runs/46235870727) |
| Also share general parser scopes | -11,008 | -16,512 | -14,112 | -14,048 | Declined | [821a661](https://github.com/sanohiro/tonari-shell/actions/runs/46235544136) |
| Merge owned and borrowed evaluator loops | -2,496 | -16 | -3,376 | -3,360 | Declined | [eb684fc](https://github.com/sanohiro/tonari-shell/actions/runs/46235285407) |
| Merge loops and look ahead once | -2,560 | -16 | -3,312 | -3,296 | Declined | [68ae309](https://github.com/sanohiro/tonari-shell/actions/runs/46236308427) |
| Use general arithmetic plan for loop headers | -5,120 | -16,512 | -5,904 | -5,888 | Declined | [807c251](https://github.com/sanohiro/tonari-shell/actions/runs/46235654961) |
| Remove private session from captured printf | -21,504 | -33,040 | -33,136 | -33,120 | Declined | [04f8fd3](https://github.com/sanohiro/tonari-shell/actions/runs/46235394180) |
| Unify numeric conversion front ends | -1,216 | +0 | -992 | -992 | Declined | [c147bdc](https://github.com/sanohiro/tonari-shell/actions/runs/46235394180) |
| Unify borrowed and owned literal replacements | -448 | +0 | -256 | -256 | Declined | [9f6eb96](https://github.com/sanohiro/tonari-shell/actions/runs/46235549102) |
| Outline declaration operand diagnostics | -1,472 | +0 | +80 | -32 | Declined | [d1e7ed5](https://github.com/sanohiro/tonari-shell/actions/runs/46235654961) |
| Install and restore stdout for file redirect | -1,344 | +0 | -1,632 | -1,632 | Declined | [631e3f1](https://github.com/sanohiro/tonari-shell/actions/runs/46235870727) |
| Carry the subscript through declaration option processing | -320 | +0 | -272 | -256 | Declined | [ee90d5b](https://github.com/sanohiro/tonari-shell/actions/runs/46237572552) |
| One short pathname writer | +64 | +0 | -48 | -32 | Declined | [a7e83e4](https://github.com/sanohiro/tonari-shell/actions/runs/46235870727) |

### Why some code remains

A child-process fallback for captured `printf -v` and `%n` removed the full private session clone. For 100 `%n` substitutions the M1 median went from 1.555 to 134.064 ms. For `-v` it went from 1.569 to 179.869 ms. Native Linux also slowed by 35.7× and 51.9×. The shipped change shares the read-only format test at three entry points and preserves private mutation and the ordinary assignment path. [A/B](https://github.com/sanohiro/tonari-shell/actions/runs/46235394180)

Unifying the owned and borrowed evaluator loops cost 1.9% on function throughput on Linux. Combining the current statement and the following condition still cost 1.8% in a second run. The common arithmetic plan lost 26.7% on a nested arithmetic loop (4.332 → 5.487 ms). Installing stdout for builtin redirections added 24.1% for 1,000 `pwd >/dev/null` operations (2.228 → 2.766 ms). A shared short pathname writer saved at most 48 text bytes on Linux and grew on the Mac. [Evaluator](https://github.com/sanohiro/tonari-shell/actions/runs/46236308427) · [Arithmetic](https://github.com/sanohiro/tonari-shell/actions/runs/46235654961) · [I/O](https://github.com/sanohiro/tonari-shell/actions/runs/46235870727)

Sharing the general parser scopes saved a further 1,600 Mac text bytes beyond subscript sharing. Active-alias eval had higher wall medians in repeated M1 trials. Paired uncertainty included parity. We kept the narrower change. The original shared pattern matcher also lost 7–13% on recursive value matches. Reusing a mutable branch cache and already-ordered endpoints removed that loss. The common word-replacement path saved only 448/256 text bytes with mixed repeats. Numeric formatting fallback took 9.565 → 11.742 ms for 10,000 conversions. Outlining twelve declaration diagnostics reduced M1 text by 1,472 bytes but increased Linux text by 80 bytes. [Parser / pattern](https://github.com/sanohiro/tonari-shell/actions/runs/46235544136) · [Words](https://github.com/sanohiro/tonari-shell/actions/runs/46235549102)

A development-only experiment in the locked grapheme dependency computed Hangul syllable ranges and stored the other ranges by start and span. All 1,112,064 valid Unicode scalars retained their category and both cached endpoints. The upstream Unicode 17 conformance test and ten editor PTY checks passed. On M1, read-only data fell by 12,800 bytes, text grew by 64 bytes and the isolated file stayed the same size. A Hangul word motion had a higher p95 (0.713 → 1.043 ms). The native Linux file fell by 12,736 bytes and text grew by 64 bytes against its path-matched control. Tonari retains the unmodified upstream crate. This experiment and the other implementation comparisons used the existing release compiler and linker settings.

### Following up on the integrated build

A 4,000-call loop with a plain local declaration took 4.956 → 5.023 ms on one Xeon and 6.839 → 6.987 ms on a second. We inspected the linked evaluator and the normal builtin and function entry points. The interpreter called the prefix-binding and restore routines even when the command had no assignments to save. Skipping both calls gave 4.909 → 4.916 ms and p95 4.960 → 4.950 ms against the base in a separate run. Removing the redundant calls cost 192 text bytes on the M1 and removed 304 text bytes on Linux relative to the integrated trial. The retained implementation still drains POSIX special-builtin assignments and restores real temporary scopes. [Reproduction](https://github.com/sanohiro/tonari-shell/actions/runs/46237968556) · [Prefix trial](https://github.com/sanohiro/tonari-shell/actions/runs/46238577585)

Other trials made different tradeoffs. Sharing the parsed declaration operand saved 320/272 text bytes, but the M1 flat associative assignment median rose from 1.622 to 1.702 ms in the physical run. Direct insertion of a fresh local and a packed paste marker still took 5.002 vs 4.946 ms and 5.064 vs 5.015 ms for the function loop on Linux. A one-scope table cache reached 5.017 vs 5.038 ms but retained an additional table per shell and grew the M1 text by 320 bytes. A cached pseudo-trap mask also left a 4.974 vs 4.921 ms function-loop difference and required scanning all installed actions when changing traps. [declare](https://github.com/sanohiro/tonari-shell/actions/runs/46237572552) · [Paste](https://github.com/sanohiro/tonari-shell/actions/runs/46238743592) · [Scope](https://github.com/sanohiro/tonari-shell/actions/runs/46238815040) · [Traps](https://github.com/sanohiro/tonari-shell/actions/runs/46238625487)

For the 40,000-filename macOS workload we compared the shared comparator, the former two comparator types, borrowed wide keys and the unmodified base. All four produced the reference Bash argument sequence. Four passes over every permutation gave 96 samples per binary. Median/p95 in ms were 169.548/215.933 for the base, 166.271/228.708 for the integrated shared comparator, 172.766/219.722 for the former comparators and 172.066/208.833 for borrowed keys. The paired shared/base median ratio was 0.997 with a 95% bootstrap interval of 0.971–1.035. The higher median from the initial 35-sample run did not repeat. The table below reports the separately rebuilt final runtime.

## Native latency

Times are median/p95 in milliseconds for the base and final candidate. The editor measures through the expected screen contents and caret position. Started-script rows exclude shell launch and verify output and status. The native workflow artifacts contain terminal samples, Bash controls, startup-to-first-command times, pipe byte counts and read-only data partitions. [Native measurements](https://github.com/sanohiro/tonari-shell/actions/runs/46245631982)

| Workload | M1 b55dcac | M1 final | Linux b55dcac | Linux final |
|---|---|---|---|---|
| single-key | 0.051/0.119 | 0.055/0.128 | 0.047/0.050 | 0.047/0.051 |
| mid-insert | 0.046/0.086 | 0.050/0.080 | 0.051/0.055 | 0.051/0.067 |
| mid-backspace | 0.044/0.071 | 0.046/0.125 | 0.049/0.067 | 0.049/0.060 |
| single-emoji | 0.054/0.098 | 0.062/0.089 | 0.047/0.069 | 0.047/0.064 |
| ime | 2.884/3.742 | 3.252/3.780 | 1.039/1.081 | 1.036/1.049 |
| multiline | 0.218/0.252 | 0.219/0.538 | 0.120/0.135 | 0.121/0.143 |
| Ctrl-R (100k entries) | 1.307/1.399 | 1.311/1.472 | 0.941/1.116 | 0.954/1.196 |
| command Tab 1 | 0.972/1.123 | 0.958/1.144 | 0.527/0.564 | 0.499/0.542 |
| command Tab 2 | 0.080/0.107 | 0.074/0.098 | 0.058/0.089 | 0.054/0.079 |
| clean-interactive | 3.318/7.031 | 3.220/3.625 | 0.522/0.562 | 0.524/0.573 |
| configured-interactive | 3.088/3.586 | 3.017/3.213 | 1.302/1.342 | 1.302/1.341 |
| login-interactive | 4.616/5.299 | 4.556/5.132 | 6.577/6.796 | 6.597/6.671 |
| agent-c | 4.207/9.580 | 4.149/4.888 | 0.238/0.329 | 0.241/0.320 |
| glob-utf8-mixed-40k | 84.313/117.853 | 84.068/102.991 | 23.822/24.176 | 23.846/24.687 |
| bindings-1000-copy | 2.996/3.221 | 3.014/3.231 | 3.605/3.662 | 3.501/3.562 |
| functions | 4.513/4.630 | 4.491/4.607 | 4.923/4.984 | 4.896/4.937 |
| substitutions | 0.505/0.656 | 0.497/0.583 | 0.201/0.242 | 0.188/0.223 |
| external | 19.169/25.687 | 19.070/24.997 | 4.658/5.108 | 4.645/4.839 |
| pipeline | 22.460/32.940 | 22.424/28.843 | 6.863/7.412 | 6.857/7.140 |
| redirect-stderr | 18.472/19.808 | 18.893/22.637 | 5.235/5.465 | 5.241/5.452 |

| Completion, history and I/O | M1 b55dcac | M1 final | Linux b55dcac | Linux final |
|---|---|---|---|---|
| 10k words, second | 0.825/0.857 | 0.558/0.591 | 1.600/1.634 | 1.326/1.360 |
| 10k words, warm | 0.015/0.020 | 0.015/0.021 | 0.035/0.066 | 0.040/0.068 |
| 100k history, old, selected row visible | 0.529/0.627 | 0.509/0.576 | 0.142/0.174 | 0.144/0.182 |
| 100k history, typeahead, selected row visible | 0.077/0.089 | 0.077/0.127 | 0.103/0.116 | 0.106/0.130 |
| 32 short pipes | 53.924/61.636 | 53.085/58.064 | 13.568/13.940 | 13.576/14.037 |
| early close | 5.888/7.296 | 5.844/7.036 | 0.885/0.932 | 0.876/0.920 |
| 64 bytes dd | 5.826/6.965 | 5.832/7.203 | 0.867/0.894 | 0.860/0.902 |
| 268435456 bytes dd | 67.633/168.731 | 71.832/189.634 | 61.719/63.475 | 62.285/63.343 |
| nvm --no-use | 7.412/10.348 | 7.541/10.276 | 4.123/4.283 | 4.122/4.286 |

## Reproduction and review

Run the release-size suite with `previous=b55dcac` and a native runner. For an independent candidate, add `variants` with a space-separated list of `label=commit` pairs and `case` with `label=workload1,workload2`. Use `release-size-perf` for the full terminal, shell, nvm and I/O comparison. The isolated script comparisons used 21–101 interleaved samples. The final sweep used 35 or more. The complete link maps, SHA-256 digests, CPU model, sections, symbol tables and per-case results are in the artifacts. The experiment inputs are reachable from `bench/distribution-size-inputs`.

```sh
gh workflow run native-benchmarks.yml --ref main -f previous=b55dcac \
  -f 'matrix={"runner":["ubuntu-24.04","macos-15"],"suite":["release-size-perf"]}'
```

An independent source review found two lost input boundaries. A partial bracketed-paste terminator at interrupt or timeout could consume or execute text at the next prompt. Alias expansion during compound lookahead could skip a following command whose meaning had just changed. Both fixes have tests through the public entry points, with checks on command status, parent state and actual bytes consumed. A large sourced group with a comment footer exposed an additional full-file reparse in the first fix. The corrected reader resumes at the physical end of the group, holds the unread footer through execution and preserves the shared descriptor offset. The independent release review checked 12 descriptor/boundary combinations and 26 alias/error/execution routes against GNU Bash 5.3.20. On the M1, seven rotating samples of 12 loads took 27.88 ms on b55dcac, 85.52 ms with the intermediate regression and 25.09 ms with the fix. The integration runs the repository Bash comparisons, PTY suite and four upstream yash POSIX shards against the previous release. [PR #62](https://github.com/sanohiro/tonari-shell/pull/62)

On native Linux, the Ubuntu GNU Bash 5.3.9 inventory gave identical verdicts for all 1,555 entries before and after the reduction. For all 86 upstream GNU groups, the driver status, exit code, timeout, diff counts and skip lists also agreed between revisions. The final inventory records 26 golden matches, 52 groups with existing differences, seven inconclusive reference runs and one separately tested interface. [Starting inventory](https://github.com/sanohiro/tonari-shell/actions/runs/46246260468) · [Final inventory](https://github.com/sanohiro/tonari-shell/actions/runs/46246130826)

On physical M1, the full rerun completed 496 shell and terminal tests with three skips, followed by 198 source-review witnesses with no differences against the expected contracts. The first run observed a FIFO read failure in the GNU Bash 5.3.20 control. In 21 separate FIFO checks each, both Tonari builds, GNU Bash 5.3.20 and Apple Bash 3.2 all returned the full contents and success.

The additional prefix-dispatch review compared 168 invocations before and after the change, including prefixed functions, POSIX mode, declarations, input builtins and state after scope exit. All matched. One pre-existing reference difference appears in six variants of the same example. With `x=outer; x=temp builtin eval 'x=inside'; echo "$x"`, both Tonari revisions print `outer`, while GNU Bash 3.2.57, 5.2.21 and 5.3.20 print `inside`. Each exits 0 with empty stderr. Direct `eval` and `command eval` print `outer` in both Tonari and GNU Bash. This audit preserves the previously shipped scope behavior.

The final tables use a physical Apple M1 with GNU Bash 5.3.20 and a native Intel Xeon 6975P-C with system GNU Bash 5.2.21. Some isolated Linux trials used an AMD EPYC 9V74 or another Xeon. The final sweep represents one Linux runner. Cold boot immediately after an OS restart was not measured. PTY and I/O p95 values remain sensitive to scheduling. The compatibility evidence covers the repository fixtures and the state each case observes.

## Shared code after the first integration

These isolated results use 71de4fe as their starting point unless the row identifies another parent. Sizes are differences from that revision within the same hosted native run. The M1 and hosted Apple linkers can cross different alignment boundaries. Whole-file numbers for the physical M1 are in the distribution table above. Each trial has its own build directory and map. A local trial that reused a Cargo target directory yielded an identical hash for two different sources. We discarded it and rebuilt from a clean target before timing.

| Change | Mac Δ __text | Mac Δ file | Linux Δ .text | Linux Δ file | Decision | Evidence |
|---|---|---|---|---|---|---|
| Ordered prompt escape offsets | -7,040 | -16,528 | -11,984 | -11,968 | Adopted | [prompt-offset](https://github.com/sanohiro/tonari-shell/actions/runs/46239855058) |
| Associative arithmetic scanner | -1,024 | +0 | -1,472 | -1,568 | Adopted | [arith-valid](https://github.com/sanohiro/tonari-shell/actions/runs/46240417321) |
| First filename completion and ignored fallback, single visit | -5,184 | +0 | -7,696 | -7,680 | Adopted | [filename-complete](https://github.com/sanohiro/tonari-shell/actions/runs/46240099505) |
| Longest matching history prefix | -3,584 | +0 | -4,560 | -4,544 | Adopted | [history-refinement](https://github.com/sanohiro/tonari-shell/actions/runs/46240099505) |
| History and completion picker page | -896 | +0 | -3,104 | -3,104 | Adopted | [picker-frames](https://github.com/sanohiro/tonari-shell/actions/runs/46240264025) |
| Reuse command substitution shape and input redirection | -256 | -16 | -144 | -128 | Adopted | [plain-once](https://github.com/sanohiro/tonari-shell/actions/runs/46240701487) |
| Plan command substitution before execution | +448 | +0 | +1,328 | +1,344 | Declined | [captured-plan](https://github.com/sanohiro/tonari-shell/actions/runs/46239849296) |
| Shared execution for helpers and ordinary captures | +768 | +0 | +1,232 | +1,248 | Declined | [capture-body](https://github.com/sanohiro/tonari-shell/actions/runs/46240099505) |
| Shared helper argument classifier | +320 | +0 | +864 | +864 | Declined | [capture-all](https://github.com/sanohiro/tonari-shell/actions/runs/46240204153) |
| Also share helper scalar classification | +0 | +0 | +288 | +288 | Declined | [capture-final2](https://github.com/sanohiro/tonari-shell/actions/runs/46240264025) |
| Route traps and queries through that classifier | -64 | +0 | +144 | +160 | Declined | [capture-forkscan](https://github.com/sanohiro/tonari-shell/actions/runs/46240518497) |
| Build child environment by inserting individual keys | -7,168 | -16,528 | -9,792 | -9,792 | Declined | [environment-map](https://github.com/sanohiro/tonari-shell/actions/runs/46239855058) |
| Common short cursor formatting | +1,088 | +0 | +1,904 | +1,920 | Declined | [cursor-writer](https://github.com/sanohiro/tonari-shell/actions/runs/46241919032) |
| Outline absolute column positioning | -128 | +0 | -720 | -704 | Declined | [cursor-column](https://github.com/sanohiro/tonari-shell/actions/runs/46241919032) |
| Resume a sourced group after a shared seek (from 93cb7bd) | +704 | +0 | -16 | +0 | Adopted | [resume-fd](https://github.com/sanohiro/tonari-shell/actions/runs/46241539843) |
| Bound speculative folded comparison (from 93cb7bd) | +384 | +0 | +176 | +192 | Adopted | [fold-ready](https://github.com/sanohiro/tonari-shell/actions/runs/46242095521) |
| Continue a quoted directory (initial correction, from 93cb7bd) | +384 | +0 | +448 | +448 | Adopted | [quote-ready](https://github.com/sanohiro/tonari-shell/actions/runs/46242095521) |
| Share the stable environment bulk build (from 9679c7d) | -6,336 | +0 | -10,096 | -10,080 | Adopted | [bulk-share](https://github.com/sanohiro/tonari-shell/actions/runs/46243017295) |
| Bound speculative work on long ignored names (from 4608a76) | +0 | +0 | +64 | +64 | Adopted | [prefix-bounded](https://github.com/sanohiro/tonari-shell/actions/runs/46243429446) |

The prompt scanner emits offsets in order. Reusing this order removes a map build and its stable sort. On physical M1, 64 nested escapes took 11.052 → 9.192 ms. On Linux the started fixture took 5.141 ms, compared with 2.062 ms for GNU Bash 5.2.21. The arithmetic scanner had two implementations that differed only in how they reached the same session. In a 20,000-iteration M1 control, shell CPU was 63 ms before and after, including associative and stored nameref operands.

With 10,000 ignored filenames, Tab to the settled draft on the M1 went from 9.905/19.521 to 5.366/7.702 ms (median/p95, 41 trials). On Linux it went from 3.762/3.799 to 2.231/2.262 ms. When one preferred file existed under a different prefix, the Linux medians were 1.643 and 1.669 ms. The initial isolated PTY comparisons use the same-run current build as their 71de4fe control. The final workflow honors the selected previous revision for per-variant PTYs as well as scripts.

History refinement now probes UTF-8 boundaries directly without allocating an offset per scalar. Every possible lower bound and success boundary in a mixed-width query, including cancellation, is covered. The single picker renderer also reuses the width calculated during clipping. In 101 M1 trials, p95 for the complete mixed-width picker screen and caret was 0.363 and 0.386 ms for two identical base binaries and 0.385 ms for the candidate. Long, matching, missing and canceled queries all restored the expected screen. Cursor-formatting alternatives grew M1 text by 1,088 bytes or grew the distributed file by 16 bytes.

The narrower capture shares the result of determining whether there is one plain command across trap listing, command lookup, function helpers and LINENO handling. It also passes the input-only result to a forked child. In 14 paired M1 samples, the ratio of elapsed time for 24,000 direct echoes was 0.942 (bootstrap 95% interval 0.911–0.990). For 3,600 redirected helpers it was 1.045 (0.976–1.181), with a CPU ratio of 1.008. Building and executing a general shared plan instead grew Linux text, and increased redirected-helper wall time by 8% in the M1 repeat. Insertion into a map for each exported variable made child-environment setup smaller, but when 4,096 exports changed across 40 launches M1 shell CPU rose from 69 to 79 ms (paired +10.3%). We kept the bulk build.

The large-group reader now differentiates an already-buffered footer from bytes appended during execution. An independent reviewer checked 18 combinations of a shared seek (to zero, inside the group, or beyond EOF), footer termination and file growth. On Darwin both the returned FD position and command count match the previous distribution. GNU Bash can finish from its original source snapshot, while Tonari also runs newly appended commands exactly once. Tests cover both observable results.

In a directory with 10,000 ignored names sharing a long prefix, looking for the eventual preferred match made the first one-pass folded implementation slower. The final scanner ignores an unchanged byte prefix and delays expensive equivalent-but-differently-spelled comparisons until the directory really has no preferred hit. Across 24 M1 trials the late mixed-case candidate went from 5.137 ms before the change to 6.310 ms in the intermediate version and 5.263 ms in the bounded version (p95 8.490 and 6.840 ms for old/final). All-ignored equal-spelling matches took 8.908 → 4.564 ms. The 768 draft comparisons exercised directories, symlinks, force settings, case preservation, accents and ZWJ emoji.

A slash in a registered completion can be argument data or a real directory separator. The final implementation distinguishes both during Tab and picker acceptance. The public PTY matrix checked 24 argument boundaries in each shell plus four Tonari picker cases. A separator already present after a closing quote is reused. For that case GNU Bash 5.3.20 inserts a second slash. Two alternatives to the quoted-name loop passed output tests but added 512 and 128 M1 text bytes without a repeatable latency gain. For the latter, a reversed 90-sample trial gave identical median times for the original and the proposed loop: 0.092 ms (plain) and 0.055 ms (space); plain-directory p95 was 0.133 versus 0.156 ms.

Child environment construction and export listings now share the stable bulk build while retaining duplicate-key precedence and the child environment cache. In 21 native AMD runs with 4,096 exports and a changing prefix assignment across 18 launches, the already-started median/p95 was 57.208/59.514 ms before and 56.907/58.630 ms with the shared constructor. Hosted Mac timings and the unchanged within-block reference both shifted, so the lower hosted Mac absolute median does not establish a speedup. The saved machine code on both platforms and the stable Linux timings distinguish this change from inserting keys individually.

A further native comparison exposed a cost for a late preferred filename even when the ignored spellings had identical case. On AMD EPYC 7763, the base/unbounded/bounded medians were 6.226/6.834/6.297 ms. If all long-prefix names were ignored, the same three versions took 15.185/6.859/12.894 ms. With ordinary short ignored prefixes they took 8.288/4.279/4.162 ms. The threshold is 32 additional common bytes. The bounded approach keeps the late-match response near the original distribution and still improves both all-ignored cases. On M1, the same long all-ignored case took 12.789/5.397/10.559 ms in 31 trials.

The independent review also found that a running reverse search could accept a deleted command after a trap changed history. Ordinary edits use a row revision check. When a row can have disappeared, the search revalidates the selected command against live memory and journal rows, yielding to pending input. An append preserves a manually chosen occurrence immediately, including the older of two identical commands; the next navigation accounts for newly appended matches. Metadata-only writes preserve the display. Six mutation and paste scenarios, chronological continuation, bounded eviction, Ctrl-S and a trap during a split key binding exercise these paths. With a 100,000-row history, always searching for the displayed command after a signal increased M1 signal-to-accept p95 from 0.129 to 1.789 ms. Deferring the rank update on append measured 0.195 ms versus 0.189 ms in its paired baseline, with the same accepted command. These are 41 interleaved samples each. Run `python3 tools/bench_history_fields.py BEFORE AFTER --entries 100000 --changed-selection --runs 41` to reproduce.

The live-history control starts with exactly 100,000 entries, selects the older of two matches, appends a different command through a trap, then checks the accepted draft. Across 41 interleaved trials, median/p95 from the append through acceptance were 0.175/0.205 → 0.172/0.200 ms on hosted macOS arm64 and 0.204/0.269 → 0.221/0.275 ms on Linux x86-64. [Native control](https://github.com/sanohiro/tonari-shell/actions/runs/46245821290)

### Remaining large implementations

In the M1 map of 71de4fe, the lexer scan, word resolver and parameter-modifier evaluator occupy 26,592, 20,820 and 13,856 text bytes respectively (20,520, 14,700 and 9,152 in the historical build). Each has one linked implementation. Their major switches implement distinct observable shell syntax and expansion rules. The scanner, subscript reader, command substitutions and matching paths were exercised. A wholesale replacement of these three implementations, all editor command handling, and an AST arena were not prototyped. Their remaining savings and performance cost are unknown.

### Repeated input and startup measurements on M1

Measurements rotated two baseline runs of the byte-identical b55dcac executable and one run of the final distribution. Values are median/p95 in ms. The PTY observer waits until the intended screen contents and cursor position are visible. The screen tests have 121 samples per executable, history and Tab have 81, and the first prompt has 101. The two base columns show variation on the same executable.

| Workload | b55dcac A | b55dcac B | Final |
|---|---|---|---|
| One emoji | 0.066/0.099 | 0.066/0.090 | 0.072/0.162 |
| Japanese IME commit | 4.380/5.334 | 4.387/5.332 | 4.370/5.319 |
| Insert in the middle | 0.059/0.142 | 0.059/0.139 | 0.066/0.143 |
| Delete in the middle | 0.048/0.108 | 0.050/0.103 | 0.048/0.117 |
| Multiline paste | 0.505/0.610 | 0.504/0.614 | 0.511/0.560 |
| Picker match | 0.418/0.536 | 0.418/0.528 | 0.422/0.502 |
| Ctrl-R (100k entries) | 1.547/2.510 | 1.585/3.458 | 1.544/3.177 |
| Miss (100k entries, through Enter) | 1.421/2.826 | 1.382/2.188 | 1.330/2.123 |
| Tab (10k files) | 4.136/5.450 | 4.128/5.000 | 4.195/5.042 |
| clean-interactive | 4.217/7.328 | 4.185/7.618 | 4.036/6.704 |
| configured-interactive | 4.035/9.042 | 4.141/8.111 | 4.085/8.524 |

All 40,000 expanded arguments matched the Bash reference in order. Across 96 balanced trials per binary, median/p95 were 148.137/243.807 ms for b55dcac and 149.517/284.211 ms for the final executable. The paired median time ratio was 1.0264, with a bootstrap 95% interval of 0.9524–1.0532.

The same 121-run screen control on native Linux x86-64 produced the following complete-display times.

| Linux workload | b55dcac A | b55dcac B | Final |
|---|---|---|---|
| One emoji | 0.048/0.059 | 0.047/0.058 | 0.048/0.064 |
| Japanese IME commit | 1.034/1.054 | 1.036/1.071 | 1.035/1.061 |
| Insert in the middle | 0.050/0.078 | 0.050/0.070 | 0.050/0.069 |
| Delete in the middle | 0.048/0.067 | 0.048/0.069 | 0.048/0.068 |
| Multiline paste | 0.121/0.139 | 0.121/0.140 | 0.121/0.151 |
| Picker match | 0.081/0.096 | 0.081/0.095 | 0.082/0.095 |

On M1, inserting one emoji in a newly opened PTY took 0.066 ms at the median on both baseline controls and 0.072 ms on the final build. Its p95 increased in the 121-sample run and decreased in the 35-sample run. We also kept three shells open, placed the caret between `abc` and `TAIL`, and alternated insertion of 😀 with a verified backspace. Over 300 insertions per executable, median/p95 were 0.0875/0.4113 and 0.0906/0.2899 ms for the two baseline controls and 0.0866/0.3312 ms for the final build. The median difference is specific to the measured fresh-terminal setup.

The first M1 transfer of 256 MiB through `dd | dd` showed higher median and p95 in the final column. In a separate rotating 61-run check with two identical starting binaries, the baseline controls took 107.012/197.751 and 104.740/196.607 ms and the final executable took 104.394/187.641 ms. Each trial verified the transferred byte count and both pipeline statuses.

The 81-run M1 repeat of the started-shell stderr redirection workload gave median/p95 of 41.415/69.567 and 39.265/55.878 ms for the two baseline controls and 39.216/52.530 ms for the integrated release.

## Second size pass against 9ffe929

The size target in this pass is a complete executable below 2,000,000 decimal bytes. The latency reference is the previous shipping Tonari, built with the pinned Rust toolchain on the same machine. See the earlier sections for the historical build and the attribution of growth. A delta in a linker map can include inlined callees. The isolated native builds below change one implementation at a time.

| Source change | Hosted Apple Δ machine code | Linux x86-64 Δ machine code |
|---|---:|---:|
| Store the bounded set of installed signal actions in signal order | −10,240 B | −18,112 B |
| Sort export names and apply child-environment overrides directly | −6,976 B | −16,704 B |
| Share expansion for a named or ordinary redirection and return its optional second operation directly | −3,520 B | −6,368 B |

The array collector also reuses the field expansion implementation, and integer array initializers share one evaluation scope. For adjacent deferred here-doc bodies a sorted sequence supports one lookup followed by a walk over contiguous ranges. The first prototype repeated the lookup for each adjacent span. At 128 bodies its M1 time grew from 20.76 to 25.01 ms. Walking the remaining spans in one traversal took 19.38 ms against 22.10 ms in its paired control. The integrated sizes include fixes from the independent source review. [Isolated native builds](https://github.com/sanohiro/tonari-shell/actions/runs/46249906354) · [Source-only integration](https://github.com/sanohiro/tonari-shell/actions/runs/46250005416)

**Other implementations tried.** A sorted vector for Readline bindings took 96.57 ms to load 10,000 reverse-ordered definitions, up from 25.49 ms. Sharing the echo and printf escape decoders extended dense escape processing by 23%, or 6% with the narrower form. A single comparator for numeric and metadata glob ordering saved 2,944 bytes of Apple machine code and zero bytes in the Apple file. It required indirect key comparisons and 15 more source lines. In a 3,000-file M1 run the numeric case improved from 48.25 to 42.05 ms and the mtime case went from 127.85 to 131.45 ms. The existing implementations remain. [Escape, trap, redirection and glob experiments](https://github.com/sanohiro/tonari-shell/actions/runs/46249546097)

**Compiler controls.** With the original implementation and no profile feedback, global `-Os` produced a 2,210,488-byte Linux binary but increased already-started function time by 24% and printf by 30%. With `-Oz` it reached 1,831,480 bytes at 2.61× the arithmetic time and 2.21× the function time. Lower inlining limits and aggressive unconditional outlining also affected the fast paths. Inlining limit 70 added 10–14% across the main Linux interpreter workloads. Unconditional outlining increased arithmetic time by 48% on Apple arm64 and 68% on Linux. Changing the Rust MIR optimization level and function merging produced no useful size gain. [Optimization levels](https://github.com/sanohiro/tonari-shell/actions/runs/46249072939) · [Inlining](https://github.com/sanohiro/tonari-shell/actions/runs/46249078219) · [Outlining and small standard library](https://github.com/sanohiro/tonari-shell/actions/runs/46249083727) · [MIR and cold splitting](https://github.com/sanohiro/tonari-shell/actions/runs/46250165714)

### Release profile and compatibility

The source-only integration at `390bf32` saved 33,056 file bytes on hosted macOS and 48,448 on Linux with the old distribution compiler settings. Further builds separated source changes from the effects of LLVM optimization level, inline limits, outlining, and profile feedback. Using a short interpreter-only profile reduced Linux size to 2,148,792 bytes with `-Oz`, but loading a large script took 14.4% longer. The same trial took 34.3% longer on macOS. Including settings and function definitions in training improved the source workload. An extra set of independently timed string and pattern operations exposed a slowdown in dense substitution and case-insensitive matches. A training trial exercised case-insensitive package matching and path normalization. The shell batches adjacent literal replacements. The latter uses four direct writes before doubling a verified sequence, preserving short and sparse replacements. [Source-only integration](https://github.com/sanohiro/tonari-shell/actions/runs/46250077384) · [Compiler trials](https://github.com/sanohiro/tonari-shell/actions/runs/46250506019) · [Independent workloads](https://github.com/sanohiro/tonari-shell/actions/runs/46252859222)

The independent review also covered parent state after captured `printf`, shell-owned array destinations in `compgen` and `wait`, exported nameref elements, the child's `_`, and here-document input and diagnostics. Regression tests check the actual parent working directory, PID slot, child environment, body bytes and diagnostic count. An alias can discard a diagnostic from a replaced input suffix, including a decoded backquote. Repeated speculative reads of 128 early-closed documents formerly produced 8,256 warnings. The selected read emits 128. The PGO trainer runs only at build time. The release build verifies its link dependencies and checks for leftover instrumentation. The training profile and linker map can be downloaded separately for reproduction. [Building and replaying the profile](guide.md#build-and-test)

### Shipping build measured against PR 62

The shipping build uses size optimization with native profile feedback from ordinary interpreter, configuration and pattern workloads. The build checks the results of that workload before accepting its profile. It retains the speed-sensitive pathname and array changes described below. The trainer and counters are build-time tools. PR CI displays the base and proposed merge on the same native runner, including headroom to the whole-file guideline. Training the same sources on another machine can produce a different profile and file size. The paired rows below are from the executables used for these latency measurements. [Maintenance guidelines](../AGENTS.md#distribution-size--配布サイズ)

The size-oriented `-Os` trial reached 1,965,536 bytes on the physical M1. On the same machine the 40,000-name UTF-8 glob slowed from 84.390 to 87.626 ms and 500 joins of a 500-element associative array from 7.412 to 7.904 ms. These increases repeated. We kept its executable as a control while changing the implementation. In the seven-way comparison on one M1, median function-loop times for the previous release, focused `-O2`, and expanded `-O2` were 4.498, 3.560 and 3.603 ms. The broader profile sped up case-insensitive matches from 3.580 to 2.735 ms. It also increased the binary to 2,245,888 bytes on M1 and 3,041,368 bytes on native Linux. Each hosted experiment compared to the previous release on its own runner. [Size-oriented trial](https://github.com/sanohiro/tonari-shell/actions/runs/46254018849) · [Focused training](https://github.com/sanohiro/tonari-shell/actions/runs/46256076020) · [Expanded training](https://github.com/sanohiro/tonari-shell/actions/runs/46256073238)

Using feedback to outline cold code with the focused training reduced the signed M1 file further to 1,954,608 bytes. In 45 interleaved M1 trials, the previous/focused/outlined builds took 4.466/4.560/6.109 ms for array extglob, 7.563/7.664/8.271 ms for the associative join and 4.311/4.318/4.785 ms for export listing. Native Linux arithmetic took 23.5% longer and array extglob 27.3% longer than the previous release. These costs rule out this smaller configuration. Darwin `strxfrm` and `wcsxfrm` keys also failed to reproduce the existing `wcscoll` order in en_US, fr_FR, de_DE and sv_SE on a 2,000-name sample. Using the transformed keys directly would change shell arguments. [Cold outlining](https://github.com/sanohiro/tonari-shell/actions/runs/46256749303)

| Bytes | M1 previous | M1 shipping | Change | Linux previous | Linux shipping | Change |
|---|---:|---:|---:|---:|---:|---:|
| Whole file | 2,162,816 | 1,982,048 | -180,768 | 2,856,888 | 2,648,952 | -207,936 |
| Machine code | 1,976,312 | 1,786,588 | -189,724 | 2,593,714 | 2,404,940 | -188,774 |
| Read-only data | 85,463 | 83,712 | -1,751 | 230,134 | 211,030 | -19,104 |
| Relocated read-only data | 22,152 | 22,072 | -80 | 22,568 | 22,504 | -64 |
| Other sections | 20,976 | 23,840 | +2,864 | 8,239 | 8,247 | +8 |
| Headers | 1,976 | 1,976 | +0 | 2,160 | 2,160 | +0 |
| Link-edit data | 32,896 | 32,352 | -544 | 0 | 0 | +0 |
| Padding and gaps | 23,041 | 31,508 | +8,467 | 73 | 71 | -2 |

Median/p95 in milliseconds on the signed physical M1 executable (41 trials per shell; 151 for the editor control) and a native Linux x86-64 runner (35 and 121). Input ends when the required text and caret are visible. Interactive startup ends at the first prompt. [Native measurements](https://github.com/sanohiro/tonari-shell/actions/runs/46263448244)

| Workload | M1 previous | M1 shipping | Linux previous | Linux shipping |
|---|---:|---:|---:|---:|
| single-key | 0.094/0.169 | 0.117/0.180 | 0.066/0.085 | 0.067/0.086 |
| mid-insert | 0.058/0.101 | 0.068/0.142 | 0.084/0.109 | 0.083/0.102 |
| ascii (4 KiB) | 2.437/2.964 | 2.518/2.758 | 4.297/4.921 | 4.309/4.610 |
| IME | 2.180/2.386 | 2.233/2.564 | 3.239/3.316 | 3.319/3.371 |
| multiline | 0.215/0.274 | 0.221/0.271 | 0.269/0.299 | 0.277/0.311 |
| Ctrl-R (100k entries) | 1.383/1.559 | 1.419/1.648 | 1.101/1.132 | 1.140/1.168 |
| picker-match | 0.320/0.491 | 0.314/0.448 | 0.137/0.164 | 0.130/0.161 |
| Tab (10k files) | 4.018/4.606 | 3.924/4.263 | 3.649/3.769 | 3.662/3.706 |
| Tab 2 | 0.082/0.100 | 0.080/0.107 | 0.092/0.099 | 0.093/0.114 |
| agent-c | 4.219/4.640 | 4.262/4.685 | 0.424/0.477 | 0.409/0.465 |
| clean-interactive | 3.347/3.731 | 3.378/3.834 | 0.755/0.824 | 0.752/0.842 |
| configured-interactive | 3.594/4.235 | 3.479/4.111 | 1.849/1.927 | 1.824/1.874 |
| login-interactive | 5.623/5.981 | 5.389/6.113 | 9.603/9.941 | 9.267/9.396 |
| glob-utf8-mixed-40k | 96.728/100.585 | 83.239/87.129 | 34.374/34.846 | 34.721/35.213 |
| bindings-1000-copy | 3.239/3.512 | 2.900/3.107 | 3.847/3.894 | 3.689/3.763 |
| functions | 4.746/5.077 | 4.237/4.505 | 6.362/6.453 | 4.686/4.864 |
| substitutions | 0.601/0.698 | 0.544/0.665 | 0.326/0.372 | 0.275/0.304 |
| external | 20.097/21.993 | 20.530/22.369 | 7.804/8.581 | 7.787/8.100 |
| pipeline | 26.066/30.292 | 26.181/29.597 | 11.442/12.973 | 11.435/12.964 |
| redirect-stderr | 22.590/23.971 | 22.440/24.223 | 8.776/9.079 | 8.740/9.340 |
| 268435456 bytes dd | 56.290/58.823 | 56.191/59.293 | 68.444/70.202 | 68.407/71.215 |
| size-source-group | 13.515/14.119 | 12.279/13.068 | 29.164/30.292 | 25.748/26.512 |

### Retuning the smaller build

On M1, selecting the locale once for Darwin's wide-string comparator brought a 40,000-file glob from 98.913 to 95.133 ms against 94.867 ms for PR 62. The signed file still occupied 1,965,536 bytes. For a large disordered directory, Tonari can sort the filename suffixes first and then check the order of adjacent full paths using the original comparator. Only inversions require another sort. The test compares every argument, including mixed-directory matches and Unicode filenames. Consuming `set` arguments in place also avoids sliding 960,000 bytes of string descriptors for 40,000 arguments.

Before the final completion change, the following physical M1 medians are from 39 interleaved trials per executable, with the shell already running. All four executables saw the same directory. The stable-slot and IndexMap builds produced the same signed file size on M1. Stable slots used 1,068 fewer bytes of machine code and took 3.729 ms for 5,000 appends against 3.887 ms. On the same native AMD EPYC runner, the IndexMap build used 12,000 more bytes. Both keep Bash's bucket order across insertion, removal, reinsertion and value changes. The shipping implementation shrinks the key table and slot storage after bulk deletion. [Native associative comparisons](https://github.com/sanohiro/tonari-shell/actions/runs/46260214642)

| Workload | PR 62 | First compact build | Stable slots | IndexMap |
|---|---:|---:|---:|---:|
| 12,000 keyed reads | 8.105 | 7.295 | 7.068 | 7.026 |
| 1,200 four-entry edits | 2.436 | 2.320 | 2.404 | 2.465 |
| 500 joins × 500 entries | 7.468 | 8.007 | 6.033 | 5.984 |
| 5,000 appends | 4.080 | 3.793 | 3.729 | 3.887 |
| 40,000 mixed names | 87.153 | 88.941 | 74.010 | 74.824 |

Outlining thresholds of 8 and 32 and a broader cold-code training set were also tried. Even after retuning, the 8 setting took 27% longer for M1 array extglob than PR 62. The 32 setting took 9% longer. The broader training set left a 15% increase. These are comparisons of complete builds against the previous release on the same machines. [Threshold 8](https://github.com/sanohiro/tonari-shell/actions/runs/46258628780) · [Threshold 32](https://github.com/sanohiro/tonari-shell/actions/runs/46258626684) · [Broader training](https://github.com/sanohiro/tonari-shell/actions/runs/46258623996)

The M1 executable links only libSystem. Linux ships a stripped static PIE. The largest M1 text symbols including inlined callees were `tonari::execute::prepared_foreground` (48,212 B), `<tonari::parser::Reader>::compound` (46,068 B), `tonari::editor::line` (32,420 B). On Linux they were `tonari::execute::prepared_foreground` (89,486 B), `<tonari::parser::Reader>::compound` (57,846 B), `tonari::editor::line` (44,737 B). A wholesale replacement of these components remains untested. The source, compiler and linker savings overlap.

### Short paths, brace expansion and remaining differences

An 18,000-name control exposed a slowdown for bare and short paths. Giving each sort worker at least 4,096 names lets four workers participate at 16,384 names when the available CPU count permits. No extra worker is used with a single available CPU. These physical M1 median/p95 times come from 29 runs per binary. Reproduce with the `glob-utf8-prefix-bare`, `glob-utf8-prefix-short` and `glob-utf8-prefix-long` cases in `tools/bench_scripts.py`.

| 18,000 filenames, ms | PR 62 | First suffix implementation | Four workers |
|---|---:|---:|---:|
| `*.txt` | 29.867/30.456 | 30.868/31.675 | 25.541/28.551 |
| `x/*.txt` | 33.099/33.958 | 34.825/35.837 | 29.242/32.334 |
| `旅行-écran-long-subdirectory/*.txt` | 80.185/91.630 | 42.696/44.860 | 36.802/38.930 |

For a product of two brace ranges, format the first row in reusable storage and copy each literal suffix directly to its final argument. The 2,600-word fixture avoids 101 temporary strings per expansion. In 57 interleaved M1 samples, 20 expansions took 1.780 ms on PR 62, 1.917 ms on the initial compact build and 1.839 ms after retuning brace expansion. The remaining difference is 3 microseconds per expansion. In the same comparison, 500 expansions of 500 dense array keys took 4.760, 5.171 and 5.080 ms. The final cost is 0.64 microseconds above PR 62 per 500-key expansion. This path formats each key directly into its final owned string and transfers the argument vector to `set`. A previous packed-key prototype with 8,192 keys took 4.739 ms against 2.020 ms for direct output. [Numeric key measurements](benchmarks.md)

Replaying the recorded M1 profile into the standard Cargo target directory reproduced the signed executable byte for byte (SHA-256 `30e5fc673fcbb33d81ad7b1c3c5a7508417145f020571a195caa6d452c83ab92`). Each native Linux job records the build profile and the checksums of both timed executables. [Native job](https://github.com/sanohiro/tonari-shell/actions/runs/46263448244)

### Visible input controls

Two labels ran the exact same previous binary in rotation with the release. Times are median/p95 milliseconds through the required text and caret update. There were 151 M1 trials per label and 121 Linux trials per label.

| Input | M1 base A | M1 base B | M1 release | Linux base A | Linux base B | Linux release |
|---|---:|---:|---:|---:|---:|---:|
| single-key | 0.111/0.159 | 0.107/0.178 | 0.119/0.174 | 0.068/0.090 | 0.067/0.085 | 0.067/0.080 |
| ascii | 2.706/4.871 | 2.700/4.634 | 2.727/5.044 | 4.285/4.437 | 4.278/4.401 | 4.283/4.431 |
| ime | 2.304/3.763 | 2.309/4.144 | 2.370/4.733 | 3.258/3.312 | 3.261/3.305 | 3.319/3.364 |
| picker-match | 0.320/0.491 | 0.317/0.523 | 0.314/0.448 | 0.137/0.164 | 0.137/0.152 | 0.130/0.161 |

### Completion picker

The 2,048-choice picker was still slower when a case-insensitive filter matched one numbered label. Prepare one matcher per query scan, share it with existing hits, and anchor on a digit for numbered labels. When the first digit match is unhelpful, switch to the leading query byte after at most two digit probes per choice. This avoids repeatedly comparing zero-padded numeric IDs. Unicode and Turkic folding still use the locale-aware scalar matcher.

On the M1, matching `unit0001` took 0.537/0.701 ms before and 0.470/0.719 ms after (median/p95, 141 trials) with the same saved profile. For a failed `z0` search across numeric IDs, the previous compact implementation took 0.491/0.733 ms. An unrestricted digit search regressed to 0.581/1.225 ms; the bounded search took 0.489/0.666 ms. The signed M1 file size stayed the same. On an Intel Xeon 6975P-C, the bounded implementation used 1,728 more file bytes. Matching 2,048 numbered choices improved from 0.102/0.125 to 0.080/0.098 ms; miss p95 improved from 0.106 to 0.096 ms and cancel p95 from 0.117 to 0.110 ms. The tables above cover the complete, freshly trained distribution builds. [Native picker comparison](https://github.com/sanohiro/tonari-shell/actions/runs/46263210678)
