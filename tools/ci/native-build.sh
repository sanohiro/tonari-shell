#!/usr/bin/env bash
set -euo pipefail
mkdir -p results "$RUNNER_TEMP/bin"
case "$NATIVE_RUNNER/$(uname -s)/$(uname -m)/$RUNNER_ARCH" in
  ubuntu-24.04/Linux/x86_64/X64) target=x86_64-unknown-linux-musl ;;
  ubuntu-24.04-arm/Linux/aarch64/ARM64) target=aarch64-unknown-linux-musl ;;
  macos-15/Darwin/arm64/ARM64) target=aarch64-apple-darwin ;;
  *) echo "Unexpected native runner $NATIVE_RUNNER / $RUNNER_ARCH" >&2; exit 1 ;;
esac
{
  git rev-parse HEAD
  uname -a
  if [[ $RUNNER_OS == Linux ]]; then
    lscpu
    taskset -pc $$
    cat /sys/fs/cgroup/cpu.max || true
    findmnt -T "$RUNNER_TEMP"
  else
    sysctl machdep.cpu.brand_string hw.ncpu
    sw_vers
  fi
} > results/host.txt
toolchain=$(sed -n 's/^ *toolchain=//p' tools/build-release.sh)
components=(--component rust-src)
if [[ $target == aarch64-apple-darwin || $target == x86_64-unknown-linux-musl ]]; then
  components+=(--component llvm-tools-preview)
fi
rustup toolchain install "$toolchain" --profile minimal "${components[@]}" --target "$target"
rustc +"$toolchain" -vV >> results/host.txt
export CARGO_TARGET_DIR="$RUNNER_TEMP/build"
if [[ $SUITE == release-size || $SUITE == release-size-perf ]]; then
  bash tools/ci/release-size-build.sh
elif [[ $SUITE == spec-previous-builtins ]]; then
  previous=$(git rev-parse --verify --end-of-options "${PREVIOUS_REVISION}^{commit}")
  git worktree add -q --detach "$RUNNER_TEMP/previous-shell" "$previous"
  echo "Tested runtime revision $previous" >> results/host.txt
  (cd "$RUNNER_TEMP/previous-shell"; cp "$(tools/build-release.sh)" "$RUNNER_TEMP/bin/current")
else
  cp "$(tools/build-release.sh)" "$RUNNER_TEMP/bin/current"
fi
if [[ $SUITE == external-yash-[0-7] || $SUITE == oils-[0-3] || $SUITE == spec-builtins || $SUITE == bensch-* ]]; then
  observer="$RUNNER_TEMP/yash-paths"
  git worktree add -q --detach "$observer" HEAD
  set -- "$observer" results/sites.json
  [[ $SUITE != bensch-* ]] || set -- "$@" --editor
  python3 tools/ci/yash-paths.py "$@"
  (cd "$observer"; cp "$(tools/build-release.sh)" "$RUNNER_TEMP/bin/paths")
fi
if [[ $SUITE == external-shared-input ]]; then
  source_dir="$RUNNER_TEMP/seekable"
  git worktree add -q --detach "$source_dir" HEAD
  for config in small:512 large:32768; do
    size=${config#*:}
    [[ $(sed -n '/^fn stdin_reader()/,/^}/p' src/input.rs | grep -Fc 'BufReader::new(file)') == 1 ]]
    sed "/^fn stdin_reader()/,/^}/s/BufReader::new(file)/BufReader::with_capacity($size, file)/" src/input.rs > "$source_dir/src/input.rs"
    (cd "$source_dir"; cp "$(tools/build-release.sh)" "$RUNNER_TEMP/bin/${config%:*}")
  done
fi
if [[ $SUITE == external-gnu-waits ]]; then
  observer="$RUNNER_TEMP/wait-source"
  git worktree add -q --detach "$observer" HEAD
  (cd "$observer"; git apply tools/ci/configure-waits.patch; cp "$(tools/build-release.sh)" "$RUNNER_TEMP/bin/observer")
fi
if [[ $SUITE == release-layout ]]; then
  git worktree add -q --detach "$RUNNER_TEMP/size-profiles" HEAD
  (cd "$RUNNER_TEMP/size-profiles"
   cat >>Cargo.toml <<'TOML'

[profile.release.package.unicode-width]
opt-level = "z"
[profile.release.package.tz-rs]
opt-level = "s"
TOML
   cp "$(tools/build-release.sh)" "$RUNNER_TEMP/bin/size-deps")
  flags=-Zmerge-functions=trampolines
  if [[ $RUNNER_OS == Linux ]]; then flags="$flags -C link-arg=-z -C link-arg=noseparate-code"; fi
  cp "$(RUSTFLAGS="$flags" tools/build-release.sh)" "$RUNNER_TEMP/bin/layout"
fi
if [[ $SUITE == release-diagnostics ]]; then
  git worktree add -q --detach "$RUNNER_TEMP/full" HEAD
  (cd "$RUNNER_TEMP/full"
   git show 9c5022e:tools/build-release.sh > tools/build-release.sh
   cp "$(tools/build-release.sh)" "$RUNNER_TEMP/bin/full")
  cp "$(RUSTFLAGS='-Zunstable-options -Cpanic=immediate-abort' tools/build-release.sh)" "$RUNNER_TEMP/bin/immediate"
fi
case "$SUITE" in
  pnut|whole-*|recurring-review|third-review|second-review|review-findings|correctness-review|shell-scaling|array-evaluation|\
  shell-paths|runtime-review|expansion-review|capture-parser|function-tables|\
  core-engine|compound-listings|listings-expansion|priority-review|startup-review|\
  audit-hot-paths|source-review|spec-hot|external-yash-*|external-review-*|\
  external-gnu-profile|parity*|probe|locale-storage|functions|throughput|history|\
  history-fields|navigation|completion-navigation|interactive-review|key-paint|syntax-editing|edit-actions|starship|rcfiles|tool-hooks|picker|budget*|inventory*)
    previous=$(git rev-parse --verify --end-of-options "${PREVIOUS_REVISION:-HEAD^}^{commit}")
    git worktree add -q --detach "$RUNNER_TEMP/base" "$previous"
    (cd "$RUNNER_TEMP/base"; cp "$(CARGO_TARGET_DIR="$RUNNER_TEMP/build-baseline" tools/build-release.sh)" "$RUNNER_TEMP/bin/baseline")
    ;;
esac
if [[ $SUITE == external-review-* || $SUITE == oils-profile-* || $SUITE == spec-profile-builtins ]]; then
  cp "$(CARGO_PROFILE_RELEASE_OPT_LEVEL=3 tools/build-release.sh)" "$RUNNER_TEMP/bin/opt-3"
fi
if [[ $SUITE == budget* || $SUITE == inventory* ]]; then
  for level in s 3; do
    cp "$(CARGO_PROFILE_RELEASE_OPT_LEVEL=$level tools/build-release.sh)" "$RUNNER_TEMP/bin/opt-$level"
  done
fi
if [[ $SUITE == history-windows ]]; then
  previous=$(git rev-parse --verify --end-of-options "${PREVIOUS_REVISION}^{commit}")
  git worktree add -q --detach "$RUNNER_TEMP/window" "$previous"
  (
    cd "$RUNNER_TEMP/window"
    cp src/history.rs "$RUNNER_TEMP/history.rs"
    for size in 4 16 32; do
      sed "s/const WINDOW: u64 = 16 \* 1024/const WINDOW: u64 = $size * 1024/" "$RUNNER_TEMP/history.rs" > src/history.rs
      grep -Fq "const WINDOW: u64 = $size * 1024;" src/history.rs
      cp "$(tools/build-release.sh)" "$RUNNER_TEMP/bin/window-$size"
    done
  )
fi
if [[ $SUITE == profiles ]]; then
  git worktree add -q --detach "$RUNNER_TEMP/old" 3999b0e
  (cd "$RUNNER_TEMP/old"; cp "$(tools/build-release.sh)" "$RUNNER_TEMP/bin/previous-profile")
  for level in s z 2 3; do
    cp "$(CARGO_PROFILE_RELEASE_OPT_LEVEL=$level tools/build-release.sh)" "$RUNNER_TEMP/bin/opt-$level"
  done
fi
if [[ $SUITE == completion && $RUNNER_ARCH == X64 ]]; then
  git worktree add -q --detach "$RUNNER_TEMP/serial" 0f9ce86
  cp tools/{build-release,pgo-workload}.sh "$RUNNER_TEMP/serial/tools/"
  (cd "$RUNNER_TEMP/serial"; cp "$(CARGO_PROFILE_RELEASE_OPT_LEVEL=2 tools/build-release.sh)" "$RUNNER_TEMP/bin/serial")
fi
for binary in "$RUNNER_TEMP"/bin/*; do
  file "$binary"
  wc -c "$binary"
  shasum -a 256 "$binary"
done >> results/host.txt
