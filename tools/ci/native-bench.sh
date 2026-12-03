#!/usr/bin/env bash
set -euo pipefail
bin="$RUNNER_TEMP/bin"
current="$bin/current"
out="$PWD/results"
ref=/bin/bash
if [[ $SUITE == release-size-perf || $SUITE == release-size && -n ${EXTERNAL_BENCH_CASE:-} ]]; then
  if [[ $RUNNER_OS == macOS ]]; then
    ref=$(brew --prefix bash)/bin/bash
    [[ -x $ref ]] || brew install bash
  fi
fi
if [[ $SUITE == release-size ]]; then
  # Optional per-variant script workloads, e.g. "lookup=r7-query-command,r7-query-type".
  # Each workload validates the result and interleaves all three releases.
  read -r -a trials <<< "${EXTERNAL_BENCH_CASE:-}"
  for trial in "${trials[@]:-}"; do
    [[ -n $trial ]] || continue
    [[ $trial =~ ^([A-Za-z0-9_-]+)=([A-Za-z0-9_,-]+)$ ]] || exit 2
    label=${BASH_REMATCH[1]}
    IFS=, read -r -a cases <<< "${BASH_REMATCH[2]}"
    args=()
    runs=${EXTERNAL_BENCH_RUNS:-21}
    for workload in "${cases[@]}"; do
      case "$workload" in
        pty-history)
          python3 tools/bench_editor_input.py "$bin/baseline" "$bin/$label" --runs "$runs" \
            --entries 100000 --mixed-history --case Ctrl-R --case Miss > "$out/size/$label-history.txt" ;;
        pty-page)
          if [[ ! -x $RUNNER_TEMP/size-env/bin/python ]]; then
            python3 -m venv "$RUNNER_TEMP/size-env"
            "$RUNNER_TEMP/size-env/bin/python" -m pip install pyte==0.8.2
          fi
          "$RUNNER_TEMP/size-env/bin/python" tools/ci/whole-editor.py --shell "before=$bin/baseline" --shell "after=$bin/$label" \
            --require before --require after --runs "$runs" --case picker-query --case picker-miss --case picker-match \
            --case picker-cancel --output "$out/size/$label-page.jsonl" > "$out/size/$label-page.txt" ;;
        pty-mutation)
          python3 tools/bench_history_fields.py "$bin/baseline" "$bin/$label" --runs "$runs" \
            --entries 100000 --changed-selection > "$out/size/$label-mutation.txt" ;;
        pty-picker)
          python3 tools/bench_history_fields.py "$bin/baseline" "$bin/$label" --runs "$runs" \
            --entries 100000 > "$out/size/$label-picker.txt" ;;
        pty-words)
          python3 tools/bench_completion.py "$bin/baseline" "$bin/$label" --bash "$ref" --runs "$runs" --reuse-words > "$out/size/$label-ordered.txt"
          python3 tools/bench_completion.py "$bin/baseline" "$bin/$label" --bash "$ref" --runs "$runs" --reuse-words --shuffled > "$out/size/$label-words.txt"
          python3 tools/ci/size-duplicate-words.py "$bin/baseline" "$bin/$label" --mode literal --shape dupes --runs "$runs" --sizes 8192 > "$out/size/$label-duplicates.txt" ;;
        pty-ignored)
          python3 tools/bench_completion.py "$bin/baseline" "$bin/$label" --bash "$ref" --runs "$runs" \
            --ignored-fallback > "$out/size/$label-ignored.txt" ;;
        pty-files)
          python3 tools/bench_completion.py "$bin/baseline" "$bin/$label" --bash "$ref" --runs "$runs" \
            --review-completion > "$out/size/$label-files.txt" ;;
        *) args+=(--case "$workload") ;;
      esac
    done
    if (( ${#args[@]} )); then
      python3 tools/bench_scripts.py "$bin/$label" --previous "$bin/baseline" --bash "$ref" \
        --timing both --runs "$runs" "${args[@]}" > "$out/size/$label-timing.txt"
    fi
  done
  exit 0
fi
if [[ $SUITE == release-size-perf ]]; then
  python3 -m venv "$RUNNER_TEMP/size-env"
  export BENCH_PYTHON="$RUNNER_TEMP/size-env/bin/python"
  "$BENCH_PYTHON" -m pip install pyte==0.8.2
  exec bash tools/ci/size-performance.sh "$bin/baseline" "$current" "$ref" "$out/performance"
fi
case "$SUITE" in
  bensch-*|oils-*|spec-builtins|spec-previous-builtins|spec-profile-builtins|spec-hot|spec-tty|spec-response|spec-fixes) exec bash tools/ci/external-spec.sh ;;
esac
if [[ $SUITE == review-perf ]]; then
  [[ $RUNNER_OS == Linux && $RUNNER_ARCH == X64 ]]
  # Exercise one known CPU-bound workload with a checked observable result.
  program='declare -A a; for ((i=0;i<50000;i++)); do a+=([k$i]=$i); done; [[ ${#a[@]} == 50000 && ${a[k49999]} == 49999 ]]'
  "$current" --norc -c "$program"
  # Hosted runners are disposable. Scope the optional user-mode profiling policy
  # to this job and restore it before artifact upload. Run Tonari as the runner.
  policy=$(cat /proc/sys/kernel/perf_event_paranoid)
  echo "$policy" > "$out/initial-perf-event-paranoid.txt"
  if (( policy > 2 )) && sudo -n sysctl -w kernel.perf_event_paranoid=2; then
    trap 'sudo -n sysctl -w "kernel.perf_event_paranoid=$policy"' EXIT
  fi
  bash tools/ci/review-perf.sh "$out" "$current" --norc -c "$program"
  exit
fi
if [[ $SUITE == whole-* ]]; then
  exec bash tools/ci/whole-audit.sh "$current" "$bin/baseline" "$out"
fi
source tools/ci/bash-source.sh
if [[ $SUITE == recurring-review ]]; then
  build_reference_bash "$RUNNER_TEMP/gnu" "$PWD/tools/ci/bash53-patches.sha256" > "$out/reference-build.txt"
  ref="$RUNNER_TEMP/gnu/bash-5.3/bash"
  python3 tests/review_nesting.py "$current" "$ref" --before "$bin/baseline" > "$out/nesting.txt"
  python3 tools/bench_history.py --local-hints --entries 8000 16000 32000 --runs 21 "$bin/baseline" "$current" > "$out/history.txt"
  python3 tests/review_r3_state.py "$current" "$ref" --before "$bin/baseline" > "$out/state.txt"
  exit
fi
if [[ $SUITE == third-review ]]; then
  build_reference_bash "$RUNNER_TEMP/gnu" "$PWD/tools/ci/bash53-patches.sha256" > "$out/reference-build.txt"
  ref="$RUNNER_TEMP/gnu/bash-5.3/bash"
  "$ref" --version > "$out/bash-version.txt"
  wc -c "$bin/baseline" "$current" > "$out/binary-sizes.txt"
  python3 tests/review_r3_state.py "$current" "$ref" --before "$bin/baseline" > "$out/state.txt"
  python3 tests/review_r3_language.py "$current" "$ref" --bench --baseline "$bin/baseline" > "$out/language.txt"
  python3 tests/review_r3_editor.py "$current" "$ref" --previous "$bin/baseline" --timing 21 > "$out/editor.txt"
  python3 tools/bench_editing.py --size 16384 --runs 15 --case Home --case 'Delete near head' \
    --case 'insert near head' "$bin/baseline" "$current" "$ref" > "$out/viewport.txt"
  python3 tests/review_r3_runtime.py "$current" -q
  for shell in "$current" "$bin/baseline" "$ref"; do
    python3 tests/review_r3_runtime.py "$shell" --bench > "$out/runtime-$(basename "$shell").txt"
  done
  exit
fi
if [[ $SUITE == second-review ]]; then
  if [[ $RUNNER_OS == macOS ]]; then
    ref=$(brew --prefix bash)/bin/bash
    [[ -x $ref ]] || brew install bash
  fi
  "$ref" --version > "$out/bash-version.txt"
  wc -c "$bin/baseline" "$current" > "$out/binary-sizes.txt"
  python3 tools/ci/second-review.py "$bin/baseline" "$current" "$ref" > "$out/scaling.txt"
  exit
fi
if [[ $SUITE == review-findings ]]; then
  reference=$ref
  if [[ $RUNNER_OS == macOS ]]; then
    reference=$(brew --prefix bash)/bin/bash
    [[ -x $reference ]] || brew install bash
  fi
  "$reference" --version > "$out/bash-version.txt"
  args=()
  while read -r name; do args+=(--case "$name"); done < <(
    PYTHONPATH=tools python3 -c 'from bench_scripts import CASES; print("\n".join(k for k in CASES if k.startswith("witness-")))'
  )
  python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$reference" \
    --timing started --runs 15 "${args[@]}" > "$out/witnesses.txt"
  # The previous release drops the bracketed prefix on this input.
  python3 tools/bench_scripts.py "$current" --bash "$reference" --timing started \
    --runs 15 --case flat-assoc-pairs > "$out/flat-pairs.txt"
  python3 tools/bench_completion.py "$bin/baseline" "$current" --bash "$reference" \
    --review-completion --runs 11 > "$out/completion.txt"
  python3 tools/bench_completion.py "$bin/baseline" "$current" --bash "$reference" \
    --command-cache --runs 15 > "$out/command-cache.txt"
  python3 tools/bench_login.py "$current" --previous "$bin/baseline" --bash "$reference" \
    --prompt --runs 31 > "$out/startup.txt"
  exit
fi
if [[ $SUITE == correctness-review ]]; then
  reference=$ref
  if [[ $RUNNER_OS == macOS ]]; then
    reference=$(brew --prefix bash)/bin/bash
    [[ -x $reference ]] || brew install bash
  fi
  "$reference" --version > "$out/bash-version.txt"
  wc -c "$bin/baseline" "$current" > "$out/binary-sizes.txt"
  file "$current" > "$out/binary-format.txt"
  if [[ $RUNNER_OS == Linux ]]; then
    readelf -d "$current" > "$out/dynamic.txt"
  else
    otool -L "$current" > "$out/dynamic.txt"
  fi
  python3 tests/review_builtins.py "$current" "$reference" --previous "$bin/baseline" --runs 11 > "$out/builtins.tsv"
  python3 tests/review_language.py "$current" "$reference" > "$out/language.txt"
  python3 tests/review_language.py "$current" "$reference" --benchmark --before "$bin/baseline" > "$out/language-times.tsv"
  python3 tests/review_runtime.py "$current" "$reference" > "$out/runtime.txt"
  python3 tests/review_interactive.py "$current" "$reference" > "$out/interactive.txt"
  python3 tools/bench_editor_input.py "$current" "$bin/baseline" "$reference" --runs 9 --entries 10000 --case commit --case paste --case Ctrl-R --case Tab > "$out/pty.txt"
  if [[ $RUNNER_OS == Linux ]]; then
    python3 tools/bench_heap.py "$bin/baseline" "$current" "$reference" --runs 5 > "$out/heap.txt"
  fi
  exit
fi
if [[ $SUITE == shell-scaling ]]; then
  REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k scaling
  PYTHONPATH=tools python3 tools/ci/shell-scaling.py "$bin/baseline" "$current" "$ref" > "$out/scaling.tsv"
  PYTHONPATH=tools python3 tools/ci/scaling-history.py "$bin/baseline" "$current" "$ref" > "$out/history-pty.txt"
  exit
fi
if [[ $SUITE == array-evaluation ]]; then
  REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k array_evaluation
  exec bash tools/ci/array-evaluation.sh "$current" "$bin/baseline" "$ref" "$out"
fi
if [[ $SUITE == shell-paths ]]; then
  REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k shell_paths
  exec bash tools/ci/shell-paths.sh "$current" "$bin/baseline" "$ref" "$out"
fi
if [[ $SUITE == runtime-review ]]; then
  REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k runtime_review
  bash tools/ci/runtime-review.sh "$current" "$bin/baseline" "$ref" "$out"
  if ! "$ref" -c 'x=${ :; }' 2>/dev/null; then
    fixture=$(mktemp -d)
    build_reference_bash "$fixture" "$PWD/tools/ci/bash53-patches.sha256" > "$out/bash-build.txt" 2>&1
    reference="$fixture/bash-5.3/bash"
    REFERENCE_BASH="$reference" python3 tests/shell.py "$current" -q -k runtime_review_current_capture
    python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$reference" --timing started --runs 15 --case runtime-current-echo --case current-shell-file-capture > "$out/current-substitution.txt"
  fi
  REFERENCE_BASH="${reference:-$ref}" python3 tests/shell.py "$current" -q > "$out/shell-tests.txt" 2>&1 || {
    cat "$out/shell-tests.txt"
    exit 1
  }
  exit
fi
if [[ $SUITE == expansion-review ]]; then
  REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -v \
    -k readonly_helper -k compiled_parameter_patterns -k utf8_scalar_length \
    -k query_prefers_executable -k keyword_operands_beyond -k memory_here_inputs \
    -k simple_lists_in_path_filters -k static_conditional_rechecks -k short_here_input \
    -k counted_read_rewinds -k physical_pwd_rechecks > "$out/compatibility.txt" 2>&1 || {
      cat "$out/compatibility.txt"
      exit 1
    }
  args=(--case source-functions-mixed --case core-parse-functions)
  while read -r name; do args+=(--case "$name"); done < <(
    PYTHONPATH=tools python3 -c 'from bench_scripts import CASES; print("\n".join(k for k in CASES if k.startswith("review-")))'
  )
  python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --timing started --runs 15 "${args[@]}" > "$out/scripts.txt"
  # The previous snapshot aborts on simple lists in these two contexts.
  python3 tools/bench_scripts.py "$current" --bash "$ref" --timing started --runs 15 \
    --case glob-ignore-simple-class --case conditional-simple-folded-class > "$out/class-lists.txt"
  for timing in whole syntax; do
    python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --timing "$timing" --runs 19 --case source-functions-mixed --case core-parse-functions > "$out/parser-$timing.txt"
  done
  python3 tools/bench_completion.py "$bin/baseline" "$current" --bash "$ref" --command-cache --runs 15 > "$out/command-tab.txt"
  exit
fi
if [[ $SUITE == capture-parser ]]; then
  args=()
  for name in capture-{position,trim,default,math,helper,helper-lines,helper-stderr} null-builtin-{out,err} source-functions-{repeat,mixed} source-literal-wrappers core-parse-functions redirected-group core-{case,test,arithmetic} pipeline; do
    args+=(--case "$name")
  done
  python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --timing started --runs 25 "${args[@]}" > "$out/scripts.txt"
  if [[ -r /usr/share/bash-completion/bash_completion ]]; then
    printf '%s\n' '. /usr/share/bash-completion/bash_completion' 'declare -F _completion_loader >/dev/null || exit 1' > "$RUNNER_TEMP/completion-rc"
    python3 tools/bench_login.py "$current" --previous "$bin/baseline" --bash "$ref" --rcfile "$RUNNER_TEMP/completion-rc" --runs 25 > "$out/bash-completion.txt"
  fi
  exit
fi
if [[ $SUITE == function-tables ]]; then
  args=()
  for name in functions-{0,200,1000}-{call,printf,colon} functions-1000-prefix core-parse-functions function-list export-function-list aliases-{0,200,1000}-miss aliases-200-{hit,braced,list} assoc-{values,keys,churn}; do
    args+=(--case "$name")
  done
  "$ref" --version > "$out/bash-version.txt"
  python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --timing started --runs 21 "${args[@]}" > "$out/scripts.txt"
  python3 tools/bench_completion.py "$bin/baseline" "$current" --bash "$ref" --reply-list --runs 21 > "$out/callback.txt"
  python3 tools/bench_completion.py "$bin/baseline" "$current" --bash "$ref" --word-list --nosort --runs 21 > "$out/words.txt"
  python3 tools/bench_completion.py "$bin/baseline" "$current" --project --runs 21 > "$out/project.txt"
  python3 tools/bench_history_fields.py "$bin/baseline" "$current" --deep-page --entries 100000 --runs 21 > "$out/history.txt"
  if [[ -r /usr/share/bash-completion/bash_completion ]]; then
    printf '%s\n' '. /usr/share/bash-completion/bash_completion' \
      'declare -F _parse_help _parse_usage _completion_loader >/dev/null || exit 1' > "$RUNNER_TEMP/completion-rc"
    python3 tools/bench_login.py "$current" --previous "$bin/baseline" --bash "$ref" --rcfile "$RUNNER_TEMP/completion-rc" --runs 31 > "$out/bash-completion.txt"
  fi
  exit
fi
if [[ $SUITE == core-engine ]]; then
  args=()
  for name in bindings-{0,200,1000}-{copy,sum,locals} bindings-1000-prefix core-{function,indexed,arithmetic,copy-arithmetic,trim,default,printf,case,test,parse-functions} local-eighty redirected-{group,if,loop,case,group-control}; do
    args+=(--case "$name")
  done
  "$ref" --version > "$out/bash-version.txt"
  python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --timing started --runs 21 "${args[@]}" > "$out/scripts.txt"
  python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --timing syntax --runs 41 --case syntax-control --case redirected-group --case core-parse-functions > "$out/syntax.txt"
  python3 tools/bench_completion.py "$bin/baseline" "$current" --bash "$ref" --command-cache --runs 31 > "$out/commands.txt"
  exit
fi
if [[ $SUITE == compound-listings ]]; then
  args=()
  for name in redirected-{group,if,loop,case,group-control} assoc-{values,keys,unquoted,churn} complete-list hash-list dirs-list function-list export-function-list trap-list trap-list-named; do
    args+=(--case "$name")
  done
  "$ref" --version > "$out/bash-version.txt"
  python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --timing started --runs 31 "${args[@]}" > "$out/scripts.txt"
  REFERENCE_BASH="$ref" python3 tests/shell.py "$current" ShellTests.test_inline_compound_terminators ShellTests.test_associative_field_cache ShellTests.test_background_trap_listing ShellTests.test_bulk_listing_format ShellTests.test_bulk_listing_errors ShellTests.test_listing_diagnostic_order > "$out/behavior.txt" 2>&1
  exit
fi
if [[ $SUITE == listings-expansion ]]; then
  args=()
  for name in shopt-list export-list declare-indexed-list brace-product local-ten local-eighty glob-bracket-list scalar-bracket-list type-list; do
    args+=(--case "$name")
  done
  "$ref" --version > "$out/bash-version.txt"
  python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --timing started --runs 31 "${args[@]}" > "$out/scripts.txt"
  REFERENCE_BASH="$ref" python3 tests/shell.py "$current" ShellTests.test_listing_diagnostic_order ShellTests.test_closed_builtin_stdout_reports_only_attempted_writes ShellTests.test_literal_brace_products ShellTests.test_indexed_listing_round_trip > "$out/behavior.txt" 2>&1
  exit
fi
if [[ $SUITE == priority-review ]]; then
  python3 tools/bench_completion.py "$bin/baseline" "$current" --bash "$ref" --command-cache --runs 41 > "$out/commands.txt"
  python3 tools/bench_history_fields.py "$bin/baseline" "$current" --entries 100000 --runs 31 > "$out/history.txt"
  args=()
  for name in function-definitions function-compound-redefinitions uncached-path-spawn printf-formats printf-assign-number umask-symbolic-query; do args+=(--case "$name"); done
  python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --timing started --runs 41 "${args[@]}" > "$out/scripts.txt"
  wc -c "$bin/baseline" "$current" > "$out/sizes.txt"
  exit
fi
if [[ $SUITE == startup-review ]]; then
  if [[ $RUNNER_OS == macOS ]]; then
    ref=/opt/homebrew/bin/bash
    [[ -x $ref ]] || brew install bash
  fi
  opts=("$bin/baseline" "$current" --bash "$ref")
  if [[ $RUNNER_OS == Linux ]]; then opts+=(--traces "$out/traces"); fi
  python3 tools/bench_startup.py "${opts[@]}" > "$out/startup.txt"
  python3 tools/bench_editor_input.py "$bin/baseline" "$current" "$ref" --case Ctrl-R --case Miss --runs 31 > "$out/unicode.txt"
  python3 tools/bench_history.py "$bin/baseline" "$current" --escaped --entries 100000 --runs 31 > "$out/history.txt"
  python3 tools/bench_editor_input.py "$bin/baseline" "$current" --entries 260000 --case Ctrl-R --case Miss --runs 31 > "$out/older.txt"
  python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --case uncached-path-spawn --case current-shell-file-capture --runs 31 --timing started > "$out/execute.txt"
  if [[ $RUNNER_OS == Linux ]]; then
    for build in baseline current; do
      strace -o "$out/capture-$build.trace" -e trace=open,openat,unlink,unlinkat,fcntl \
        "$bin/$build" -c 'umask 777; x=${ printf "%s" "$0"; }; test "$x" = witness' witness
    done
  fi
  wc -c "$bin/baseline" "$current" > "$out/sizes.txt"
  exit
fi
if [[ $SUITE == audit-hot-paths ]]; then
  if [[ $RUNNER_OS == macOS ]]; then
    if [[ ! -x /opt/homebrew/bin/bash ]]; then brew install bash; fi
    ref=/opt/homebrew/bin/bash
  fi
  args=()
  for name in here-string-builtin-read mapfile-here redirected-pwd redirected-pwd-null external-null-output conditional-chain eval-conditionals printf-formats printf-assign-number umask-symbolic-query history-at-limit arithmetic-live-bound completion-registration brace-range strings regex substitute-class trim-middle-star arithmetic functions case-classes glob; do args+=(--case "$name"); done
  python3 tools/bench_scripts.py "$current" --bash "$ref" --previous "$bin/baseline" \
    --runs 21 --timing whole "${args[@]}" > "$out/workloads.txt"
  exit
fi
if [[ $SUITE == release-diagnostics || $SUITE == release-layout ]]; then
  if [[ $RUNNER_OS == macOS && -x /opt/homebrew/bin/bash ]]; then ref=/opt/homebrew/bin/bash; fi
  if [[ $SUITE == release-diagnostics ]]; then variants=(full immediate); else variants=(size-deps layout); fi
  for variant in "${variants[@]}"; do
    python3 tools/bench_scripts.py "$current" --bash "$ref" --previous "$bin/$variant" \
      --runs 15 --timing whole --case arithmetic --case functions --case strings --case regex \
      --case glob --case printf-formats > "$out/$variant.txt"
  done
  exit
fi
if [[ $SUITE == source-review ]]; then
  if [[ $RUNNER_OS == Linux ]]; then
    docker run --rm -e EXTERNAL_BENCH_CASE -e EXTERNAL_BENCH_RUNS -e TONARI_TEST_BASHDB=1 -v "$PWD/tests/compat/fixtures/bashdb-main.inc:/usr/share/bashdb/bashdb-main.inc:ro" -v "$PWD:/repo:ro" -v "$bin:/shells:ro" ubuntu:26.04 bash -ec '
      apt-get update -qq && apt-get install -qq --no-install-recommends python3 netbase locales >/dev/null
      localedef -i de_DE -f UTF-8 de_DE.UTF-8
      args=()
      if [[ -n ${EXTERNAL_BENCH_RUNS:-} ]]; then args+=(--runs "$EXTERNAL_BENCH_RUNS"); fi
      if [[ -x /shells/baseline ]]; then args+=(--first /shells/baseline); fi
      for name in ${EXTERNAL_BENCH_CASE:-}; do args+=(--case "$name"); done
      python3 /repo/tests/compat/source_review.py /bin/bash /shells/current "${args[@]}"
    ' > "$out/source-review.jsonl"
  else
    if [[ ! -x /opt/homebrew/bin/bash ]]; then brew install bash; fi
    args=()
    if [[ -n ${EXTERNAL_BENCH_RUNS:-} ]]; then args+=(--runs "$EXTERNAL_BENCH_RUNS"); fi
    if [[ -x $bin/baseline ]]; then args+=(--first "$bin/baseline"); fi
    for name in ${EXTERNAL_BENCH_CASE:-}; do args+=(--case "$name"); done
    python3 tests/compat/source_review.py /opt/homebrew/bin/bash "$current" "${args[@]}" > "$out/source-review.jsonl"
  fi
  exit
fi
if [[ ( $SUITE == inventory* || $SUITE == budget* ) && $RUNNER_OS == Linux ]]; then
  base=debian:trixie-slim
  if [[ $SUITE == *-ubuntu ]]; then
    base=ubuntu:26.04
    version=5.3
    digest=0d5cd86965f869a26cf64f4b71be7b96f90a3ba8b3d74e27e8e9d9d5550f31ba
  fi
  fixture=$(mktemp -d)
  download_bash "$version" "$digest" "$fixture/bash-src.tar.gz"
  docker build -t tonari-audit -f tests/compat/Dockerfile --build-arg BASE="$base" --build-arg GNU_SHA256="$digest" "$fixture"
  run=(docker run --rm --init --network none --tmpfs /tmp:exec,mode=1777,size=1g -v "$PWD:/repo:ro" -v "$current:/tonari:ro")
  "${run[@]}" --entrypoint sh tonari-audit -ec 'uname -m; /bin/bash --version; cat /etc/os-release' >> "$out/host.txt"
  distro=Debian; [[ $SUITE == *-ubuntu ]] && distro=Ubuntu
  arch=x64; [[ $RUNNER_ARCH == ARM64 ]] && arch=arm64
  if [[ $SUITE == inventory-correctness* ]]; then
    mkdir "$fixture/devices"
    sudo mknod -m 000 "$fixture/devices/block" b 240 0
    "${run[@]}" -v "$fixture/devices:/fixtures:ro" -v "$PWD/tests/compat/fixtures/bashdb-main.inc:/usr/share/bashdb/bashdb-main.inc:ro" tonari-audit --correctness-only > "$out/audit.json"
    exit
  fi
  if [[ $SUITE == inventory-trap* ]]; then
    for attempt in 1 2 3; do
      "${run[@]}" --entrypoint python3 tonari-audit tests/compat/upstream.py --source /gnu --helpers /helpers \
        --bash /bin/bash --tonari /tonari --only run-trap > "$out/trap-$attempt.json"
    done
    exit
  fi
  if [[ $SUITE == budget* ]]; then
    extra=(--runs 9); [[ $SUITE == *-parts* ]] && extra+=(--components)
    [[ $SUITE == budget-extra-parts* ]] && extra+=(--runs 31)
    if [[ $SUITE == budget-extra* ]]; then
      run+=(-v "$RUNNER_TEMP/reuse/timings.json:/timings.json:ro")
      extra+=(--inventory /timings.json)
    fi
    if [[ $SUITE == budget-parity* ]]; then
      run+=(-v "$RUNNER_TEMP/reuse:/replay:ro")
      extra=(--release-only --runs 31 --above-bash /replay/budget/replay.jsonl /replay/inventory/additional.jsonl)
    fi
    "${run[@]}" -v "$bin:/candidates:ro" --entrypoint python3 tonari-audit tests/compat/replay_budget.py \
      --lane "$distro$arch" --bash /bin/bash --bin /candidates "${extra[@]}" > "$out/replay.jsonl"
    exit
  fi
  "${run[@]}" --entrypoint python3 tonari-audit tests/shell.py /tonari -q
  "${run[@]}" tonari-audit --correctness-only > "$out/audit.json"
  "${run[@]}" -v "$out/audit.json:/audit:ro" tonari-audit --reuse-audit /audit > "$out/timings.json"
  "${run[@]}" -v "$bin:/candidates:ro" -v "$out/timings.json:/timings.json:ro" --entrypoint python3 tonari-audit tests/compat/replay_budget.py \
    --lane "$distro$arch" --bash /bin/bash --bin /candidates --inventory /timings.json > "$out/additional.jsonl"
  exit
fi
if [[ $RUNNER_OS == macOS ]]; then
  if [[ $SUITE == external-* || $SUITE == inventory || $SUITE == parity-commands || $SUITE == parity-invocation || $SUITE == foreground || $SUITE == navigation || $SUITE == edit-actions || $SUITE == starship || $SUITE == rcfiles || $SUITE == budget* ]]; then
    gnu="$RUNNER_TEMP/gnu"
    mkdir -p "$gnu"
    download_bash "$version" "$digest" "$RUNNER_TEMP/bash.tar.gz"
    tar -xzf "$RUNNER_TEMP/bash.tar.gz" --strip-components=1 -C "$gnu"
    (cd "$gnu"; ./configure --without-bash-malloc > configure.log && make -j3 > build.log)
    ref="$gnu/bash"
  else
    if [[ ! -x /opt/homebrew/bin/bash ]]; then brew install bash; fi
    ref=/opt/homebrew/bin/bash
  fi
  if [[ $SUITE == budget* ]]; then
    extra=(--runs 9); [[ $SUITE == *-parts* ]] && extra+=(--components)
    [[ $SUITE == budget-extra-parts* ]] && extra+=(--runs 31)
    if [[ $SUITE == budget-extra* ]]; then extra+=(--inventory "$RUNNER_TEMP/reuse/timings.json"); fi
    if [[ $SUITE == budget-parity* ]]; then
      extra=(--release-only --runs 31 --above-bash "$RUNNER_TEMP/reuse/budget/replay.jsonl" "$RUNNER_TEMP/reuse/inventory/additional.jsonl")
    fi
    python3 tests/compat/replay_budget.py --lane macOSarm64 --bash "$ref" --bin "$bin" "${extra[@]}" > "$out/replay.jsonl"
    exit
  fi
  if [[ $SUITE == inventory ]]; then
    REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q
    python3 tests/compat/audit.py --source "$gnu" --bash "$ref" --tonari "$current" > "$out/audit.json"
    python3 tests/compat/bench.py --source "$gnu" --bash "$ref" --tonari "$current" --audit "$out/audit.json" > "$out/timings.json"
    python3 tests/compat/replay_budget.py --lane macOSarm64 --bash "$ref" --bin "$bin" --inventory "$out/timings.json" > "$out/additional.jsonl"
    exit
  fi
fi
"$ref" --version >> "$out/host.txt"
run() {
  local label=$1
  shift
  echo "::group::$label"
  "$@" | tee "$out/$label.txt"
  echo "::endgroup::"
}
history_case() {
  local label=$1
  shift
  run "$label" python3 tools/bench_editor_input.py --require-bash-parity --samples "$out/$label.samples.jsonl" "$@"
}
# Compare the runner's real login files as well as our isolated profile fixtures.
if [[ $RUNNER_OS == Linux && ( $SUITE == functions || $SUITE == throughput ) ]]; then
  check_home="$RUNNER_TEMP/check-home"
  mkdir -p "$check_home"
  cp /etc/skel/.bashrc /etc/skel/.profile "$check_home/"
  for build in baseline current; do
    for profile in /etc/profile /etc/profile.d/*.sh; do
      if ! "$bin/$build" --noprofile --norc -n "$profile" >/dev/null 2>&1; then
        echo "$profile"
      fi
    done > "$out/$build.syntax"
    (cd "$check_home"
     env -i HOME="$PWD" TERM=dumb LC_ALL=C PATH=/usr/bin:/bin "$bin/$build" --login -ic \
       'echo "$SHLVL/$HISTCONTROL/$HISTSIZE"; type -t ll; :' </dev/null
    ) > "$out/$build.stdout" 2> "$out/$build.stderr"
  done
  for stream in stdout stderr syntax; do
    diff -u "$out/baseline.$stream" "$out/current.$stream"
  done
fi
case "$SUITE" in
  external-paths-*|external-review-*|external-check-shellspec|external-shellspec|external-fumiyas|external-unixwin|external-luish|external-gnu-hello|external-gnu-profile|external-gnu-waits|external-gnu-pairs)
    suite=${SUITE#external-}
    set --
    if [[ $suite == paths-* ]]; then
      suite=${suite#paths-}
      toolchain=$(sed -n 's/^ *toolchain=//p' tools/build-release.sh)
      rustup component add llvm-tools-preview --toolchain "$toolchain"
      sysroot=$(rustc +"$toolchain" --print sysroot)
      host=$(rustc +"$toolchain" -vV | sed -n 's/^host: //p')
      export LLVM_PROFDATA="$sysroot/lib/rustlib/$host/bin/llvm-profdata"
      export LLVM_COV="$sysroot/lib/rustlib/$host/bin/llvm-cov"
      CARGO_TARGET_DIR="$RUNNER_TEMP/coverage-build" RUSTFLAGS='-C instrument-coverage' cargo +"$toolchain" build --locked
      export TONARI_COVERAGE_BINARY="$RUNNER_TEMP/coverage-build/debug/tonari"
    fi
    if [[ $suite == review-* ]]; then
      suite=${suite#review-}
      set -- "$bin/baseline" "$bin/opt-3"
    fi
    if [[ $suite == fumiyas ]] && ! command -v zsh >/dev/null; then sudo apt-get update -qq && sudo apt-get install -y zsh; fi
    if [[ $suite == unixwin && $RUNNER_OS == macOS ]] && ! command -v stdbuf >/dev/null; then
      if ! brew list --versions coreutils >/dev/null; then brew install coreutils; fi
      export SHELLBENCH_COREUTILS
      SHELLBENCH_COREUTILS="$(brew --prefix coreutils)/libexec/gnubin"
    fi
    run "$SUITE" bash tools/ci/external-shell.sh "$suite" "$current" "$ref" "$@" ;;
  starship)
    case "$NATIVE_RUNNER" in
      ubuntu-24.04) platform=x86_64-unknown-linux-musl; sha=10c8eb4cb3b761d9bf59ea828444c2dab36c900b7d69a69e08814b286969df89 ;;
      ubuntu-24.04-arm) platform=aarch64-unknown-linux-musl; sha=341f5cbf24699fa0b27ec88965ad25f862ea09e15d35a543fd6ffdff1d2aa00d ;;
      macos-15) platform=aarch64-apple-darwin; sha=5362da8cb2928f98f3ce0ffda697cf0f8de70081db000dae316d6d3a404f6cf0 ;;
    esac
    archive="$RUNNER_TEMP/starship.tar.gz"
    curl --retry 3 -fsSL "https://github.com/starship/starship/releases/download/v1.27.0/starship-$platform.tar.gz" -o "$archive"
    echo "$sha  $archive" | shasum -a 256 -c -
    tar -xzf "$archive" -C "$RUNNER_TEMP" starship
    starship_bench=(python3 tools/bench_starship.py "$bin/baseline" "$current" "$ref" --starship "$RUNNER_TEMP/starship")
    run starship "${starship_bench[@]}" --runs 25
    run starship-long "${starship_bench[@]}" --long-prompts-only --runs 15 ;;
  edit-actions)
    REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k last_arg -k test_undo -k edited_read -k split_terminal_packets
    run actions python3 tools/bench_edit_actions.py "$bin/baseline" "$current" "$ref" --runs 21
    run binding-bursts python3 tools/bench_editing.py "$bin/baseline" "$current" "$ref" --binding-bursts --runs 31
    if [[ $RUNNER_OS == Linux ]]; then
      cpu=$(python3 -c 'import os;print(min(os.sched_getaffinity(0)))')
      run actions-one-cpu taskset -c "$cpu" python3 tools/bench_edit_actions.py "$bin/baseline" "$current" "$ref" --runs 15
    fi ;;
  syntax-editing)
    run counted-put python3 tools/bench_draft_editing.py "$current" --bash "$ref" --counted-put --runs 11
    run multiline python3 tools/bench_draft_editing.py "$bin/baseline" "$current" --bash "$ref" --runs 11
    run edits python3 tools/bench_syntax.py "$bin/baseline" "$current" --bash "$ref" --runs 31 ;;
  interactive-review)
    run review python3 tools/bench_interactive_review.py "$bin/baseline" "$current" --runs 9
    run file-ghost python3 tools/bench_inline_completion.py "$bin/baseline" "$current" --files 20000 --runs 11 ;;
  key-paint)
    controls=(--bash "$ref" --previous "$bin/baseline")
    if command -v fish >/dev/null; then controls+=(--fish "$(command -v fish)"); fi
    run keys python3 tools/bench_key_paint.py "$current" "${controls[@]}" --runs 51 ;;
  completion-navigation)
    run selection python3 tools/bench_completion_keys.py "$bin/baseline" "$current" --bash "$ref" --runs 15
    run hashes python3 tools/bench_completion_keys.py "$bin/baseline" "$current" --hashes 1200 --runs 15
    run symlinks python3 tools/bench_picker.py "$bin/baseline" "$current" --first-page --symlinks --files 6000 --bash "$ref" --runs 15 ;;
  navigation)
    REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k navigation
    run navigation python3 tools/bench_navigation.py "$bin/baseline" "$current" --bash "$ref" --runs 21
    if [[ $RUNNER_OS == Linux ]]; then
      cpu=$(python3 -c 'import os;print(min(os.sched_getaffinity(0)))')
      run navigation-one-cpu taskset -c "$cpu" python3 tools/bench_navigation.py "$bin/baseline" "$current" --bash "$ref" --runs 15
    fi ;;
  history-fields)
    REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k history_word -k history_fragment -k reverse_search -k escaped_journal -k search_paste
    run fields python3 tools/bench_history_fields.py "$bin/baseline" "$current" --runs 21
    if [[ $RUNNER_OS == Linux ]]; then
      cpu=$(python3 -c 'import os;print(min(os.sched_getaffinity(0)))')
      run fields-one-cpu taskset -c "$cpu" python3 tools/bench_history_fields.py "$bin/baseline" "$current" --runs 15
    fi
    run literal python3 tools/bench_editor_input.py "$current" "$ref" --case Ctrl-R --runs 21 ;;
  picker)
    REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k picker -k completion -k abbreviated_paths
    run picker python3 tools/bench_picker.py "$bin/baseline" "$current" --runs 31
    run listing python3 tools/bench_completion.py "$current" --bash "$ref" --listing --runs 21 ;;
  parity-mixed)
    shells=("$current" "$bin/baseline" "$ref")
    history_case oldest "${shells[@]}" --mixed-history --case Ctrl-R --prompt-time --runs 41
    history_case oldest-ascii "${shells[@]}" --mixed-history --case Ctrl-R --ascii-query --prompt-time --runs 41
    history_case missing "$current" "$ref" --mixed-history --case Miss --prompt-time --runs 21 ;;
  parity-history)
    shells=("$current" "$bin/baseline" "$ref")
    history_case oldest "${shells[@]}" --case Ctrl-R --prompt-time --runs 61
    history_case missing "$current" "$ref" --case Miss --prompt-time --runs 41
    history_case oldest-ascii "${shells[@]}" --case Ctrl-R --ascii-query --prompt-time --runs 41
    history_case million "${shells[@]}" --case Ctrl-R --entries 1000000 --prompt-time --runs 21
    history_case missing-ascii "$current" "$ref" --case Miss --ascii-query --prompt-time --runs 21
    for rank in 20 900; do
      history_case "rank-$rank" "${shells[@]}" --case Ctrl-R --history-rank "$rank" --prompt-time --runs 41
    done
    run bursts python3 tools/bench_history.py "$current" "$bin/baseline" --entries 1000000 --bursts --runs 21 ;;
  parity-jobs)
    run jobs python3 tests/compat/job_latency.py "$current" "$bin/baseline" "$ref" --runs 41 ;;
  parity-commands)
    [[ $RUNNER_OS == macOS ]]
    python3 tests/compat/replay_budget.py --release-only --also-single --bin "$bin" --bash "$ref" --lane macOSarm64 --runs 31 \
      --only 1073fad1c5f9 27e15ee9fb24 2d8b87809a57 486d0a5c94f0 48f0f68f324f 4dbd86b7239c \
             ac121d4b6180 b231f00edd90 d2003b0a862e e4c5cb7b4108 e75fc215bb04 > "$out/replay.jsonl" ;;
  parity-invocation)
    [[ $RUNNER_OS == macOS ]]
    python3 tests/compat/replay_budget.py --self-invocation --release-only --bin "$bin" --bash "$ref" --lane macOSarm64 \
      --runs 61 --only b231f00edd90 > "$out/replay.jsonl" ;;
  external-shared-input)
    python3 tools/ci/yash-stdin.py --bash "$ref" --current "$current" --small "$bin/small" --large "$bin/large" > "$out/stdin.jsonl" ;;
  external-yash-*)
    if [[ $SUITE == external-yash-signal-cost ]]; then
      cc -O2 tools/bench_spawn.c -o "$bin/spawn-control"
      python3 tools/ci/yash-signals.py --tonari "$current" --bash "$ref" \
        --control "$bin/spawn-control" --runs 31 > "$out/signals.jsonl"
      exit
    fi
    if [[ $SUITE == external-yash-plain ]]; then
      python3 tools/ci/yash-throughput.py --first "$bin/baseline" --tonari "$current" --bash "$ref" \
        --case plain-script --case plain-script-30 --runs 81 > "$out/throughput.jsonl"
      exit
    fi
    if [[ $SUITE == external-yash-notify ]]; then
      python3 tools/bench_notify.py "$bin/baseline" "$current" "$ref" > "$out/notify.jsonl"
      exit
    fi
    if [[ $SUITE == external-yash-builtins ]]; then
      python3 tools/ci/yash-throughput.py --first "$bin/baseline" --tonari "$current" --bash "$ref" \
        --case symbolic-umask --case set-flags > "$out/throughput.jsonl"
      exit
    fi
    if [[ $SUITE == external-yash-spawn ]]; then
      cc -O2 tools/bench_spawn.c -o "$bin/spawn-control"
      python3 tools/ci/yash-throughput.py --first "$bin/baseline" --tonari "$current" --bash "$ref" \
        --spawn-control "$bin/spawn-control" --case spawn --runs 81 > "$out/throughput.jsonl"
      exit
    fi
    root="$RUNNER_TEMP/yash"
    git init -q "$root"
    git -C "$root" fetch -q --depth 1 https://github.com/magicant/yash.git 1cdb509a617894ed96a12c33b43bcd7adb6f1ff5
    git -C "$root" checkout -q --detach FETCH_HEAD
    if [[ $SUITE == external-yash-budget-* ]]; then
      python3 tools/ci/yash-repeats.py "$root" "$out" "$RUNNER_TEMP/reuse" "$current" "$ref"
      exit
    fi
    if [[ $SUITE == external-yash-pipelines ]]; then
      cc -O2 tools/bench_spawn.c -o "$bin/spawn-control"
      python3 tools/ci/yash-throughput.py --first "$bin/baseline" --tonari "$current" --bash "$ref" \
        --spawn-control "$bin/spawn-control" > "$out/throughput.jsonl"
      selection=(--fixture pipeline-p.tst)
    elif [[ $SUITE == external-yash-assignment-order ]]; then
      python3 tools/ci/yash-throughput.py --first "$bin/baseline" --tonari "$current" --bash "$ref" \
        --case literal-prefix-redirect --case expanded-prefix-redirect --runs 13 > "$out/throughput.jsonl"
      REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k posix_
      selection=(--fixture simple-p.tst)
    elif [[ $SUITE == external-yash-options ]]; then
      python3 tools/ci/yash-throughput.py --first "$bin/baseline" --tonari "$current" --bash "$ref" \
        --case print-options --case replay-options --runs 21 > "$out/throughput.jsonl"
      selection=(--fixture set-p.tst)
    elif [[ $SUITE == external-yash-script-path ]]; then
      selection=(--fixture quote-p.tst --fixture unset-p.tst --fixture simple-p.tst)
    elif [[ $SUITE == external-yash-io ]]; then
      selection=(--fixture redir-p.tst --fixture cmdsub-p.tst --fixture quote-p.tst --fixture read-p.tst
                 --fixture umask-p.tst --fixture cd-p.tst --fixture command-p.tst)
    elif [[ $SUITE == external-yash-recheck ]]; then
      python3 tools/ci/yash-throughput.py --first "$bin/baseline" --tonari "$current" --bash "$ref" > "$out/throughput.jsonl"
      python3 tools/ci/yash-signals.py --tonari "$current" --bash "$ref" > "$out/signals.jsonl"
      selection=(--fixture alias-p.tst --fixture shift-p.tst --fixture kill2-p.tst --fixture set-p.tst
                 --fixture path-p.tst --fixture wait-p.tst --fixture sigstop7-p.tst)
    else
      selection=(--trace-shell "$bin/paths" --shard "${SUITE##*-}/8")
    fi
    python3 tools/ci/yash-posix.py "$root" "$out" --prepare --require-bash-passes --bash "$ref" --tonari "$current" \
      --previous "$bin/baseline" --runs "${EXTERNAL_BENCH_RUNS:-3}" "${selection[@]}"
    if [[ $SUITE == external-yash-[0-7] && ${EXTERNAL_BENCH_RUNS:-3} == 3 ]]; then
      # Repeat outliers on the same machine and build, with clean upstream fixtures.
      replay="$RUNNER_TEMP/yash-repeats"
      git -C "$root" worktree add -q --detach "$replay" HEAD
      python3 tools/ci/yash-repeats.py "$replay" "$out/repeats" "$out" "$current" "$ref"
    fi ;;
  locale-storage)
    if [[ $RUNNER_OS == Linux ]]; then
      for lang in de_DE ja_JP fr_FR pl_PL fa_IR; do sudo localedef -i "$lang" -f UTF-8 "$lang.UTF-8"; done
      python3 tools/ci/time-locales.py "$current" "$ref" --require-match > "$out/time-locales.jsonl"
    fi
    run regional-time python3 tools/ci/spec-fix-timings.py "$current" "$bin/baseline" "$ref" --trials 41 --case 'regional time' ;;
  probe)
    cc -O2 tools/bench_spawn.c -o "$bin/spawn-control"
    run probes python3 tools/bench_scripts.py "$current" --bash "$ref" --previous "$bin/baseline" --timing started --runs 41 \
      --spawn-control "$bin/spawn-control" --case redirected-subshells --case descriptor-moves --case directory-stack \
      --case builtin-output --case builtin-output-long --case external --case external-env --case external-wide-argv --case external-many-locals --case arithmetic --case arithmetic-live-bound --case functions --case pipeline --case external-substitutions \
      --case merged-pipeline --case merged-pipeline-redirect --case redirect-stderr --case background-subshell-wait \
      --case printf-list-newline --case printf-list-count \
      --case heredoc-external-file --case here-string-capture --case here-string-builtin-read --case mapfile-trapped-pipe --case mapfile-exit-pipe \
      --case capture-positional-program --case capture-scalar-program \
      --case array-slice-reference --case array-slice-dense --case array-slice-sparse --case array-index-fields --case array-assoc-order --case array-assoc-small \
      --case substitute-single-scalar --case trim-fixed-width --case substitute-fixed-class --case substitute-fixed-width
    run ordered-replies python3 tools/bench_completion.py "$current" "$bin/baseline" --bash "$ref" --reply-list --runs 31
    run ordered-words python3 tools/bench_completion.py "$current" "$bin/baseline" --bash "$ref" --nosort --reuse-words --runs 31
    run sorted-words python3 tools/bench_completion.py "$current" "$bin/baseline" --bash "$ref" --reuse-words --runs 21
    run duplicate-history python3 tools/bench_history_fields.py "$current" "$bin/baseline" --deep-page --entries 100000 --runs 15 ;;
  foreground)
    run foreground python3 tests/compat/foreground.py "$current" "$ref" ;;
  history-windows)
    shells=("$bin/window-4" "$bin/window-16" "$bin/window-32" "$ref")
    run oldest python3 tools/bench_editor_input.py "${shells[@]}" --case Ctrl-R --runs 61
    for rank in 20 300 900; do
      run "rank-$rank" python3 tools/bench_editor_input.py "${shells[@]}" --case Ctrl-R --runs 41 --history-rank "$rank"
    done
    run history-bursts python3 tools/bench_history.py "$bin/window-4" "$bin/window-16" "$bin/window-32" --bursts --entries 100000 1000000 --runs 21 ;;
  history)
    cc -O2 tools/bench_spawn.c -o "$bin/scan-control"
    run tab python3 tools/bench_editor_input.py "$current" "$bin/baseline" "$ref" --case Tab --scan-control "$bin/scan-control" --runs 41
    run reverse-search python3 tools/bench_editor_input.py "$current" "$bin/baseline" "$ref" --case Ctrl-R --runs 41
    run bursts python3 tools/bench_history.py "$current" "$bin/baseline" --bursts --entries 100000 1000000 --runs 21
    run escaped python3 tools/bench_history.py "$current" "$bin/baseline" --escaped --entries 1000000 --runs 21 ;;
  throughput)
    REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k foreground
    REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k large_glob
    run foreground-external python3 tools/bench_foreground.py "$current" "$ref" --previous "$bin/baseline" --runs 31
    cc -O2 tools/bench_spawn.c -o "$bin/spawn-control"
    run scripts python3 tools/bench_scripts.py "$current" --bash "$ref" --previous "$bin/baseline" \
      --spawn-control "$bin/spawn-control" --timing started --runs 31
    run startup python3 tools/bench.py "$current" --bash "$ref" --compare-tonari Previous "$bin/baseline" \
      --case prompt --case startup --case loop --runs 71 ;;
  functions)
    REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q -k function
    run functions python3 tools/bench_scripts.py "$current" --bash "$ref" --previous "$bin/baseline" \
      --case function-redefinitions --case function-definitions --case function-wrapper-redefinitions \
      --case function-compound-redefinitions --case function-loop-redefinitions --case functions \
      --case function-redefine-and-call --case function-literal-calls --runs 61
    run startup python3 tools/bench.py "$current" --bash "$ref" --compare-tonari Previous "$bin/baseline" \
      --case prompt --case startup --case loop --runs 101 ;;
  editing)
    for size in 96 65536; do
      run "editing-$size" python3 tools/bench_editing.py "$current" "$ref" --size "$size" --runs 11
    done
    run steady python3 tools/bench_editing.py "$current" "$ref" --size 65536 --steady 512 --runs 3
    run input python3 tools/bench_editor_input.py "$current" "$ref" --large --runs 13
    run history python3 tools/bench_history.py "$current" --bursts --entries 0 1000 100000 1000000 --runs 21
    run escaped python3 tools/bench_history.py "$current" --escaped --entries 1000000 --runs 21
    if [[ $RUNNER_OS == Linux ]]; then
      cpu=$(python3 -c 'import os;print(min(os.sched_getaffinity(0)))')
      run one-cpu-editing taskset -c "$cpu" python3 tools/bench_editing.py "$current" "$ref" --size 65536 --runs 11
      run one-cpu-steady taskset -c "$cpu" python3 tools/bench_editing.py "$current" "$ref" --size 65536 --steady 512 --runs 3
      run one-cpu-input taskset -c "$cpu" python3 tools/bench_editor_input.py "$current" "$ref" --large --runs 13
    fi ;;
  completion)
    for n in 10000 100000; do
      run "files-$n" python3 tools/bench_completion.py "$current" --bash "$ref" --files "$n" --runs 19
    done
    for mode in listing callback scan-key long-line word-list reuse-words; do
      run "$mode" python3 tools/bench_completion.py "$current" --bash "$ref" "--$mode" --runs 21
    done
    run project python3 tools/bench_completion.py "$current" --project --runs 21
    run picker python3 tools/bench_picker.py "$current" --runs 21
    shells=("$current")
    if [[ -f $bin/serial ]]; then shells+=("$bin/serial"); fi
    run branches python3 tools/bench_completion.py "${shells[@]}" --branches --runs 41
    if [[ $RUNNER_OS == Linux ]]; then
      cpu=$(python3 -c 'import os;print(min(os.sched_getaffinity(0)))')
      run branches-one taskset -c "$cpu" python3 tools/bench_completion.py "${shells[@]}" --branches --runs 41
      run scan-key-one taskset -c "$cpu" python3 tools/bench_completion.py "$current" --bash "$ref" --scan-key --runs 21
    fi ;;
  execution)
    curl --retry 3 -fsSL https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.5/nvm.sh -o "$RUNNER_TEMP/nvm.sh"
    run startup python3 tools/bench.py "$current" --bash "$ref" --nvm-script "$RUNNER_TEMP/nvm.sh" --runs 101
    run direct python3 tools/bench.py "$current" --bash "$ref" --case direct-series --runs 51
    run login python3 tools/bench_login.py "$current" --bash "$ref" --prompt --runs 51
    cc -O2 tools/bench_spawn.c -o "$bin/spawn-control"
    run scripts python3 tools/bench_scripts.py "$current" --bash "$ref" --spawn-control "$bin/spawn-control" --runs 21
    run parent-state python3 tools/bench_scripts.py "$current" --bash "$ref" --state-mib 32 --case pipeline --case external --case external-substitutions --runs 21
    run streams python3 tools/bench_streams.py "$current" "$ref" --runs 17
    run external-io python3 tools/bench_streams.py "$current" "$ref" --case redirect --case pipe --sizes 64 16777216 268435456 --runs 21
    run capture python3 tools/bench_file_capture.py "$current" "$ref" --runs 21
    if [[ $RUNNER_OS == Linux ]]; then run heap python3 tools/bench_heap.py "$current" "$ref" --runs 7; fi ;;
  tool-hooks)
    REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q
    run tool-hooks bash tools/ci/tool-hooks.sh ;;
  rcfiles)
    REFERENCE_BASH="$ref" python3 tests/shell.py "$current" -q
    rc="$RUNNER_TEMP/rc"
    mkdir -p "$rc"
    : > "$rc/empty"
    # Same 94,826-byte Git completion source used in the original macOS measurement.
    curl --retry 3 -fsSL \
      https://raw.githubusercontent.com/git/git/v2.54.0/contrib/completion/git-completion.bash -o "$rc/git.bash"
    echo "56264a168d862c2a51305fe2a3450edf04590d8bafa42c2d061e6f992985fc0f  $rc/git.bash" | shasum -a 256 -c -
    printf '. "%s"\ndeclare -F __git_complete >/dev/null || exit 1\n' "$rc/git.bash" > "$rc/git"
    printf '%s\n' 'for ((i=0; i<4000; i++)); do : ready; done' '[[ $i == 4000 ]] || exit 1' > "$rc/builtins"
    cat > "$rc/light" <<'RC'
alias ll='ls -l'
export PATH="$HOME/.local/bin:$PATH"
nvm() { unset -f nvm; . "$HOME/.nvm/nvm.sh" && nvm "$@"; }
alias ll >/dev/null && declare -F nvm >/dev/null || exit 1
RC
    python3 - "$rc" <<'PYRC'
import sys
from pathlib import Path
rc = Path(sys.argv[1])
(rc / "large").write_text("large_fn() {\n return 0\n" +
    "".join(f"  : line-{i:04d}-padding-abcdef\n" for i in range(760)) +
    "}\nlarge_fn || exit 1\n")
body = "if true; then\n" + "  if true; then\n    : nested\n  fi\n" * 300
for name, literal in (("nested", ""), ("quoted", "  : <<'END'\nif true; then\nEND\n")):
    (rc / name).write_text(body + literal + "  verified=loaded\nfi\n")
PYRC
    printf 'eval "$(<"%s")" || exit 1\ndeclare -F large_fn >/dev/null || exit 1\n' "$rc/large" > "$rc/eval-large"
    for name in nested quoted; do
      printf 'eval "$(<"%s")" || exit 1\n[[ $verified == loaded ]] || exit 1\n' "$rc/$name" > "$rc/eval-$name"
    done
    for name in empty light git large eval-large eval-nested eval-quoted builtins; do
      run "rc-$name" python3 tools/bench_login.py "$current" --previous "$bin/baseline" --bash "$ref" --rcfile "$rc/$name" --runs 41
    done
    if [[ -r /usr/share/bash-completion/bash_completion ]]; then
      printf '%s\n' '. /usr/share/bash-completion/bash_completion' \
        'declare -F _parse_help _parse_usage _completion_loader >/dev/null || exit 1' > "$rc/bash-completion"
      run rc-bash-completion python3 tools/bench_login.py "$current" --bash "$ref" --rcfile "$rc/bash-completion" --runs 41
    fi
    run eval python3 tools/bench_scripts.py "$current" --previous "$bin/baseline" --bash "$ref" --timing started --runs 25 \
      --case eval-fixed --case eval-changing --case eval-arguments --case eval-alternating \
      --case eval-nested --case eval-multiline --case eval-function --case eval-alias --case eval-conditionals --case cdable-vars ;;
  profiles)
    run levels python3 tools/bench.py "$current" --bash "$ref" --compare-tonari Old "$bin/previous-profile" --compare-tonari Os "$bin/opt-s" --compare-tonari Oz "$bin/opt-z" --compare-tonari O3 "$bin/opt-3" --runs 101
    for level in s z 3 previous-profile; do
      other="$bin/opt-$level"; [[ $level == previous-profile ]] && other="$bin/previous-profile"
      run "scripts-$level" python3 tools/bench_scripts.py "$current" --previous "$other" --bash "$ref" --timing started --runs 15
    done
    run history python3 tools/bench_history.py "$current" "$bin/previous-profile" "$bin/opt-s" "$bin/opt-z" "$bin/opt-3" --entries 1000000 --bursts --runs 21
    run completion python3 tools/bench_completion.py "$current" "$bin/previous-profile" "$bin/opt-s" "$bin/opt-z" "$bin/opt-3" --files 100000 --runs 19
    run input python3 tools/bench_editor_input.py "$current" "$bin/previous-profile" "$bin/opt-s" "$bin/opt-z" "$bin/opt-3" --case commit --runs 21 ;;
  *) echo "Unknown suite: $SUITE" >&2; exit 2 ;;
esac
