#!/usr/bin/env bash
# Compare the shipping executables on the same native host. The editor observer
# uses pyte==0.8.2. All reported p95 values refer to measurements in milliseconds.
set -euo pipefail
if [[ $# != 4 ]]; then
  echo 'usage: size-performance.sh BEFORE AFTER GNU_BASH OUTPUT_DIRECTORY' >&2
  exit 2
fi
before=$1
after=$2
reference=$3
out=$4
python=${BENCH_PYTHON:-python3}
runs=${BENCH_RUNS:-35}
mkdir -p "$out"
export PYTHONPATH="$PWD/tools${PYTHONPATH:+:$PYTHONPATH}"
"$python" -c 'import pyte'
{
  uname -a
  "$reference" --version
  "$python" --version
  wc -c "$before" "$after" "$reference"
  shasum -a 256 "$before" "$after" "$reference"
  printf 'trials per shell: %s\n' "$runs"
} > "$out/programs.txt"

# Get the observer and script through the same public entry points on all hosts.
"$python" tools/ci/whole-editor.py --shell "before=$before" --shell "after=$after" \
  --shell "bash=$reference" --require before --require after --runs "$runs" \
  --case single-key --case single-emoji --case mid-insert --case mid-backspace \
  --case ascii --case ime --case multiline --case split-home \
  --output "$out/editor.jsonl" > "$out/editor.txt"
# Rotate two labels for the same baseline executable to expose PTY scheduling noise.
"$python" tools/ci/whole-editor.py --shell "base=$before" --shell "base2=$before" --shell "ship=$after" \
  --require base --require base2 --require ship --runs "${BENCH_EDITOR_CONTROL_RUNS:-121}" \
  --case single-key --case single-emoji --case ascii --case ime --case mid-insert --case mid-backspace --case multiline --case picker-match \
  --output "$out/important-control.jsonl" > "$out/important-control.txt"
"$python" tools/bench_editor_input.py "$before" "$after" "$reference" --runs "$runs" \
  --entries 100000 --mixed-history --case Ctrl-R --case Miss --case Tab --prompt-time \
  --samples "$out/history.jsonl" > "$out/history.txt"
"$python" tools/bench_completion.py "$before" "$after" --bash "$reference" --runs "$runs" \
  --command-cache > "$out/completion.txt"
"$python" tools/bench_completion.py "$before" "$after" --bash "$reference" --runs "$runs" \
  --reuse-words > "$out/words-ordered.txt"
"$python" tools/bench_completion.py "$before" "$after" --bash "$reference" --runs "$runs" \
  --reuse-words --shuffled > "$out/words-shuffled.txt"
"$python" tools/bench_completion.py "$before" "$after" --bash "$reference" --runs "$runs" \
  --ignored-fallback > "$out/ignored-files.txt"
# The previous release closes the quote too early in plain directory names.
"$python" tools/bench_completion.py "$after" --bash "$reference" --runs "$runs" \
  --quoted-directories > "$out/quoted-directories.txt"
"$python" tools/bench_history_fields.py "$before" "$after" --runs "$runs" --entries 100000 \
  > "$out/history-picker.txt"
"$python" tools/ci/whole-startup.py "$before" "$after" "$reference" --runs "$runs" \
  --only clean-interactive --only configured-interactive --only agent-c --only login > "$out/prompt.jsonl"

# Source only after a ready marker. Each fixture checks stdout, stderr and status.
"$python" tools/bench_scripts.py "$after" --previous "$before" --bash "$reference" \
  --timing started --runs "$runs" --case glob-utf8-large-repeat --case glob-utf8-mixed-40k --case bindings-1000-copy \
  --case functions --case substitutions --case brace-product --case r7-array-keys --case r7-array-assoc \
  --case printf-list-count --case printf-formats \
  --case core-printf --case external --case pipeline --case redirect-stderr \
  --case size-source-group --case size-source-footer --case size-changing-env --case export-list \
  --case size-eval-alias --case size-completion-actions --case size-scalar-parts --case size-array-parts \
  > "$out/started.txt"

# Check complete transfers and statuses, including a reader that exits early.
"$python" tools/bench_pipe_controls.py "$before" "$after" "$reference" --runs "$runs" > "$out/pipes.txt"

# Measure a complete launch and verify initialization of the distributed nvm script.
# A cached copy can also be supplied for offline runners.
nvm=${BENCH_NVM_SCRIPT:-$out/nvm.sh}
expected=cd6f374433a22ec01919a834cf59d03e0ba07c226bed460a50ef5eecc38c39ef
valid_nvm() {
  [[ -f $1 ]] && [[ $(shasum -a 256 < "$1") == "$expected "* ]]
}
if ! valid_nvm "$nvm"; then
  if [[ -n ${BENCH_NVM_SCRIPT:-} ]]; then
    echo "Supplied nvm script does not match v0.40.5" >&2
    exit 1
  fi
  download=$(mktemp "$out/.nvm.XXXXXXXX")
  trap 'rm -f "$download"' EXIT
  curl --retry 3 -fsSL https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.5/nvm.sh -o "$download"
  valid_nvm "$download"
  mv -f "$download" "$nvm"
fi
"$python" tools/bench.py "$after" --compare-tonari Previous "$before" --bash "$reference" \
  --case nvm --nvm-script "$nvm" --runs "$runs" > "$out/nvm.txt"
