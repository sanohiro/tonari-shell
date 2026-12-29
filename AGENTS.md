# Recording project knowledge

When an investigation produces a reusable finding or changes a design decision, update [the engineering notes](docs/engineering-notes.md) in English and Japanese. Record what was observed, why it matters to Tonari, and the test, command or measurement that can verify it. Include the environment when it affects the result.

Keep benchmark tables and run conditions in [the benchmark record](docs/benchmarks.md). Link to the relevant evidence from the notes. When new evidence changes a conclusion, date the update and explain what changed.

## Unexpected shell behavior during development / 作業中に見つけたシェルの異常

Whenever a shell behaves unexpectedly during ordinary work, identify the interpreter that handled the input. In the affected shell, run `printf '%s\n' "${BASH_VERSION-}"`. Tonari's built-in value ends in `-tonari` even when the login executable is named `bash` and `$0` is `-bash`. A nested shell can inherit `$SHELL`. If the interpreter is uncertain, check the affected process's executable or the runner's actual invocation, including the script interpreter.

If Tonari handled the input, promptly record a dated observation in [the engineering notes](docs/engineering-notes.md), even if it happened only once. Include the executable path and Tonari release (`--version`) or commit when known, the input or keystrokes with sensitive values redacted, the expected and observed result, and whether it reproduces. Mark the cause as unconfirmed until verified.

普段の作業中にシェルが予想と違う動きをしたら、その入力を処理したシェルで `printf '%s\n' "${BASH_VERSION-}"` を実行する。Tonari の組み込み値は、ログイン用の実行ファイル名が `bash`、`$0` が `-bash` のときも末尾が `-tonari` になる。`$SHELL` は子シェルにも引き継がれる。判定が曖昧なら、該当プロセスの実行ファイルか、ランナーやスクリプトが実際に起動したインタープリターを確認する。

Tonari で起きたら、一度きりでもその時点で[開発ノート](docs/engineering-notes.md)に日付付きで記録する。分かる範囲で実行ファイルのパスと Tonari の版（`--version`）またはコミット、機密値を伏せたコマンドやキー操作、期待した結果と実際の結果、再現状況を残す。原因を確認するまでは「原因未確認」とする。

# Commit and pull request language / コミットと PR の言語

Write commit messages, pull request titles and descriptions, and comments on pull requests, issues and reviews in English, including when the conversation with the maintainer is in another language. Documentation keeps the English and Japanese rule above.

コミットメッセージ、PR のタイトルと本文、PR・issue・レビューへのコメントは、作業中の会話の言語にかかわらず英語で書く。ドキュメントは上記のとおり英語と日本語で記録する。

# Runtime dependencies

Use the Rust standard library or a pure Rust crate for individual algorithms, including editing, Unicode processing, history, completion and expansion. Use native APIs for OS facilities such as process control and terminal I/O. Additional native dependencies need a concrete functional or measured performance reason. Check behavior, latency, binary size and transitive native dependencies when adding a crate. Ship one executable per target. The Linux releases use static musl and must pass the build script’s static PIE and shared dependency checks. Inspect macOS linkage with `otool -L`. Sort Linux pathname expansions by UTF-8 byte order in all locales. Preserve macOS locale collation and explicit completion order such as `complete -o nosort`.

# Distribution size / 配布サイズ

| Native release | Hard release limit (bytes) | Maintenance guideline (bytes) | Next reduction target (bytes) |
|---|---:|---:|---:|
| macOS arm64 | 3,000,000 | 2,500,000 | 2,200,000 |
| Linux x86-64 static PIE | 4,000,000 | 3,300,000 | 3,000,000 |
| Linux arm64 static PIE | 4,000,000 | — | — |

Every shipped executable must fit within its hard release limit, inclusive, measured in decimal bytes before compression. Packaging must fail if any target exceeds its limit, even by one byte.

出荷する実行ファイルは、圧縮前のファイル全体を十進バイトで測る。macOS は 3,000,000 B 以下、Linux は amd64・arm64 とも 4,000,000 B 以下を必須とし、1 B でも超えたらリリースを止める。

## Pull request runners / PR のランナー

Never schedule a macOS runner for a pull request, including package checks and manually dispatched PR benchmarks. Use Linux runners for PR CI and check macOS locally. Reserve hosted macOS for releases and independent runs outside PRs. Run `ruby tools/ci/check-pr-runners.rb` after workflow changes.

PR ではパッケージ検証・手動で起動する PR 用ベンチマークも含めて macOS ランナーを使用しない。PR の CI は Linux で行い、macOS は手元で確認する。ホスト型 macOS はリリースや PR とは独立した実行に限る。ワークフローを変更したら上記のコマンドで検証する。

For PRs affecting the distribution, review the native comparison of the target branch and proposed merge, including whole-file and machine-code bytes. The guideline applies to the complete file, including growth accumulated across PRs. When merging above it, record what grew and what improved in the PR. Give native timings for a speed gain or the case fixed for a compatibility change. Keep the faster implementation when shrinking it slows input, history, completion or startup. An overage does not raise the guideline.

配布物に影響する PR は、同じ実機でビルドしたマージ先と変更後のファイル全体・機械語のバイト数と差分を確認する。維持目安は過去の PR の増加を含むファイル全体に適用する。超過したまま採用するときは、増えた箇所と改善内容を PR に残す。高速化なら対象操作の実測、互換性修正なら直ったケースを示す。入力・履歴・補完・起動が遅くなるときは速い実装を残す。超過に合わせて目安を自動で引き上げない。

# Checking Bash compatibility and speed

For optimization ideas, see [fast OSS implementations by operation](docs/performance-references.md).
高速化のヒントは[処理別の OSS 参考実装一覧](docs/performance-references.md)から探せます。

Prefer responsive typing, history and completion, fast startup and lower execution times when selecting a release profile. Use the same implementation across CPU families where possible. Base performance exceptions on an interleaved native comparison with the common implementation on the relevant targets. Use emulation and binary translation for functional checks. Record the executable size alongside those measurements. A modest size increase is acceptable for a meaningful speed improvement. At comparable performance, choose the smaller binary.

Use the reference-derived [feature audit](docs/compatibility.md) when changing shell behavior. Add a direct Bash witness for new functionality, including its observable result. Compare release timing on the same machine and filesystem after the behavior matches. Aim for 1/2 of Bash time, with 2/3 as the upper target for shell work. Accept parity for very short operations and workloads whose elapsed time is dominated by the same OS operation or wait. Use absolute times and run-to-run variation to judge close results. Where a short operation repeats in a script, also measure its throughput in a running shell. Record outstanding differences and target misses in the matrix. Before updating the performance baseline, run the previous-snapshot comparison and inspect newly failing names and modes.

When measuring a tool that ships Bash scripts, run its unmodified integration with the same settings in both shells. Time the operation someone actually waits for and verify its result. If initialization can be deferred, report startup and first use separately so the cost of the first command stays visible.

Bash スクリプトを使うツールは、配布されたスクリプトをそのまま両方のシェルで同じ設定で動かす。ユーザーが待つ操作を計測し、期待した結果が得られることも確認する。遅延読み込みを測る場合は、起動時間と初回操作の待ち時間をそれぞれ記録する。

## Required optimization pass for new or extended features / 機能追加・拡張時の高速化

Before merging a new or extended feature, implement and measure at least one concrete optimization of its first working version, even if that version already meets the Bash target.

1. Verify the result and time the first implementation on a representative workload through the feature’s normal entry point. Include Bash on the same workload when it provides equivalent behavior. For a Tonari-only feature, use the first working implementation as the baseline.
2. Identify a cost in that workload, implement a change to reduce it, then repeat the same correctness check and native release benchmark. For interactive features, time the relevant input through the visible response.
3. Keep the change if it preserves behavior and gives a repeatable improvement. If it does not, keep the better implementation. Record the workload, reproduction command, before/after timings, applicable Bash timing and the reason for the decision in the benchmark record. If Tonari still misses the target, continue tuning where the measurements identify avoidable shell work.

機能を追加・拡張したら、マージ前に必ず、最初に正しく動いた版を基準に少なくとも一度は具体的な高速化を実装して測る。初回から Bash 比の目標を達成した場合も対象とする。実際の使い方で結果を確認し、同じ入力・実機・リリース条件で初回版、改善案、同等機能のある Bash を比較する。対話機能では入力から画面に結果が出るまでを測る。再現する改善を採用し、採否にかかわらず再現コマンド・実測値・判断理由を記録する。未達でシェル側に削れるコストが見えている場合は改善を続ける。

When reviewing a benchmark suite, inspect the implementation reached by every published case, including cases already below the performance target. Record the relevant function, the work the input actually triggers, and whether copying, parsing, lookup, allocation or system calls can be removed. Verify changes through the original workload and a Bash behavior witness. Record unavailable tools and sample failures explicitly.

ベンチマークの見直しでは、目標を達成済みの項目も含め、公開した各ケースが通る実装を確認する。該当関数、入力が実際に行わせる処理、コピー・解析・探索・割り当て・システムコールを省けるかを記録する。変更は元のベンチと Bash の動作照合で検証し、実行できない試験やツールも明記する。

## Interactive completion and history / 対話補完と履歴

Use Bash as the reference for shell syntax, quoting and installed completion definitions. Use fish as a reference for everyday editing. When changing completion or history, walk the affected interaction from the first keystroke through the visible hint, Tab list, selection or cancellation, and the actual argv on Enter. Exercise empty history, a fresh session with saved history, and a changed working directory as applicable. Keep the observed fish version, intentional differences and regression witnesses in the [compatibility guide](docs/compatibility.md).

Bash の構文・引用・補完定義を引き継ぎながら、日常の入力操作は fish を参考にする。候補を返す関数だけで判断せず、入力を始めてから薄い表示・一覧・確定・取り消し、Enter で渡る引数まで端末で確かめる。対象に応じて履歴が空の状態、端末を開き直した状態、作業場所を変えた状態も試す。

## Independent review / 独立レビュー

Before merging every PR, use the [Tonari review skill](.agents/skills/tonari-review/SKILL.md) with a fresh OpenAI `review-agent`. Review the full PR and affected callers on the first pass. For a localized fix, close the review once the incremental diff and its direct effects have been checked and the reproductions pass. Widen the review only when the fix changes behavior across callers or invalidates earlier review conclusions; name the affected paths. Keep an in-progress PR in draft. After fixes, local checks and incremental review are complete, push the final candidate and mark the PR ready once for full CI. A PR opened ready is already a final candidate. If the candidate changes after CI starts, return it to draft and mark it ready again after the batch. Before merging, verify successful final checks for the current head. Include the independent check of related unchanged source in the first pass for critical parser, expansion, process/FD/signal, input, history or completion changes. Apply the same check within the agreed scope of a subsystem audit. Obtain source-derived hypotheses before disclosing prior findings. Collect all in-scope findings from a review pass, fix them together in the same PR and request one re-review of the batch. Include regressions introduced by the PR. Report unrelated findings separately and leave their investigation and repair outside this PR. Flag any unrelated failing merge check explicitly. Record the regression check, native timing and the rationale for any intentional difference before closing.

各 PR の初回は差分全体と影響する呼び出し元を独立レビューする。局所的な修正は、前回からの追加差分と直接の影響先を確認し、再現テストが通ればレビューを閉じる。複数の呼び出し元の挙動や以前のレビューの前提が変わる場合に限り、該当する経路を挙げて範囲を広げる。作業中の PR はドラフトにして、修正・手元の確認・差分レビューを済ませてから最終候補を push し、一度だけ Ready にしてフル CI を起動する。完成済みの PR は最初から Ready で開ける。検証開始後に候補を変更する場合はドラフトに戻し、まとめて修正した後に再度 Ready にする。マージ前に現在の先端で最終チェックが成功したことを確認する。構文解析・展開・プロセス・FD・シグナル・入力・履歴・補完の重要な変更では、未変更の関連コードも初回に別のレビュアーに渡す。分野別監査でも依頼された範囲で同じ確認を行う。仮説を受け取ってから既知の所見と照合する。一巡のレビューで出た対象内の指摘と、この PR が起こした回帰は、同じ PR 内でまとめて修正し、一括で再レビューする。無関係な所見は別件として報告し、その調査や修正でこの PR を広げない。別件がマージ条件に抵触する場合は明記する。回帰試験・実機計測・意図して残す差の根拠を記録してから監査を閉じる。[日本語の運用手順](docs/review.ja.md)

# Intentional differences from Bash

Use Bash as the compatibility reference for supported scripts and tool interfaces. When a Bash behavior breaks a documented Tonari guarantee, keep the Tonari behavior. Record the input, observed Bash and Tonari outputs, and rationale in the compatibility guide and add a regression test. Validate Tonari extensions against their own documented result. Keep observed Bash version differences and outstanding implementation gaps identifiable in the audit.

Bash の不具合や対象外の制約を再現すると Tonari の仕様を壊す場合は、Tonari の仕様を優先します。実際の入力、両者の出力、採用理由を互換性ガイドとテストに残します。Tonari 独自の機能は自身の仕様で検証し、未実装や Bash の版による違いも区別できるようにします。

When Bash and Tonari return the same result, still check whether the behavior is
correct. If both reproduce a bug or the behavior is demonstrably wrong, fix
Tonari and accept the resulting difference from Bash. Keep a minimal witness of
the observable problem, the reason for the expected behavior, and a regression
test for Tonari's corrected result. Apply this rule to jointly failing cases and
to upstream assertions that explicitly expect a Bash bug. Check the ordinary
expectation separately from any shell-specific annotation, including the script's
actual arguments, output, status and side effects. Account for the reference
version, runner and external commands when they affect the result.

Bash と Tonari が同じ結果を返す場合も、挙動の正しさを確認します。双方がバグを
再現する場合や、挙動が明らかにおかしい場合は Tonari を修正し、修正によって
生じる Bash との差を許容します。問題を再現する最小の入力、期待する挙動の根拠、
修正結果を守る回帰テストを残します。両シェルが失敗した試験と、Bash の既知の
バグを期待値にしている試験にも適用します。上流の通常期待値とシェル固有の
注記を個別に照合し、実際の引数、出力、終了状態、副作用を確認します。参照した
Bash の版、ランナー、外部コマンドが結果に影響した場合は、その条件も記録します。

When closing a compatibility audit, follow each discrepancy through the relevant GNU and Tonari code. Fix defects in the supported behavior, including defects shared with Bash. If an upstream driver stops early, exercise its later supported cases independently. Rerun the affected suites on the resulting release, complete the optimization pass above, and record the witness and rationale for each retained difference. Ask the user when the outcome requires a product decision.

互換性監査では差分を両方の実装まで追い、対象範囲の不具合は Bash と共通のものも含めて直す。上流の試験が途中で止まったら、後続の対象ケースを単独で実行する。修正版で再試験と上記の速度検証を行い、残す差には入力・結果・理由を記録する。仕様を選び直す必要がある場合はユーザーに判断を求める。
