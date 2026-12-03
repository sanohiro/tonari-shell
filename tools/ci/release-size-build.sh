#!/usr/bin/env bash
# Build native distribution artifacts with a linker map, using one fixed source path.
set -euo pipefail
root=$PWD
out="$root/results/size"
source_dir="$RUNNER_TEMP/size-source"
export TONARI_SIZE_MAP="$RUNNER_TEMP/tonari.map"
mkdir -p "$out" "$RUNNER_TEMP/bin"
resolve() { git rev-parse --verify --end-of-options "${1}^{commit}"; }
baseline=$(resolve "${PREVIOUS_REVISION:-b55dcac}")
current=$(resolve HEAD)
historical=$(resolve 0bf6aa0)
git worktree add -q --detach "$source_dir" "$historical"
# Inject reporting options only on the final link. Do not change dependency
# codegen flags or Cargo's metadata hashes. Each release still runs its checks.
export RUSTC_WRAPPER="$RUNNER_TEMP/size-rustc"
cat > "$RUSTC_WRAPPER" <<'WRAPPER'
#!/usr/bin/env bash
case " $* " in
  *" --crate-name tonari "*)
    case $(uname -s) in
      Darwin) set -- "$@" "-Clink-arg=-Wl,-map,$TONARI_SIZE_MAP" ;;
      Linux) set -- "$@" "-Clink-arg=-Map=$TONARI_SIZE_MAP" -Clink-arg=--no-demangle ;;
    esac ;;
esac
exec "$@"
WRAPPER
chmod +x "$RUSTC_WRAPPER"
build() {
  local label=$1 commit=$2 artifact
  # This detached worktree is private to this runner and may have our
  # replacement historical release script from the previous build.
  git -C "$source_dir" checkout --detach --force -q "$commit"
  if [[ $label == historical ]]; then
    git show "$baseline:tools/build-release.sh" > "$source_dir/tools/build-release.sh"
    if git cat-file -e "$baseline:tools/pgo-workload.sh" 2>/dev/null; then
      git show "$baseline:tools/pgo-workload.sh" > "$source_dir/tools/pgo-workload.sh"
    fi
  fi
  rm -f "$TONARI_SIZE_MAP"
  # Separate target directories prevent Cargo from reusing a previous binary
  # when switching between revisions in a single checkout.
  artifact=$(cd "$source_dir" && CARGO_TARGET_DIR="$RUNNER_TEMP/size-build-$label" tools/build-release.sh)
  cp "$artifact" "$RUNNER_TEMP/bin/$label"
  if [[ -d "$RUNNER_TEMP/size-build-$label/release-profiles" ]]; then
    cp -R "$RUNNER_TEMP/size-build-$label/release-profiles" "$out/$label-profiles"
  fi
  cp "$TONARI_SIZE_MAP" "$out/$label.map"
  printf '%s\t%s\n' "$label" "$commit" >> "$out/revisions.tsv"
  python3 "$root/tools/ci/release-size.py" capture "$artifact" "$out/$label.map" > "$out/$label.json"
}
compare() {
  python3 tools/ci/release-size.py compare "$out/$1.json" "$out/$2.json" > "$out/$1-to-$2.txt"
}
build historical "$historical"
build baseline "$baseline"
compare historical baseline
profiles=("$out"/baseline-profiles/x86_64-unknown-linux-musl/*.profdata)
[[ ${#profiles[@]} == 1 && -s ${profiles[0]} ]]
export TONARI_PGO_PROFILE=${profiles[0]}
build current "$current"
compare baseline current
# Supply independent name=revision pairs through the workflow matrix, e.g.
# "variants":"dispatch=0123456 parser=1234567". Never execute input as code.
read -r -a variants <<< "${SIZE_VARIANTS:-}"
for variant in "${variants[@]:-}"; do
  [[ -n $variant ]] || continue
  [[ $variant =~ ^([a-zA-Z0-9_-]+)=(.+)$ ]] || { echo "Expected name=revision" >&2; exit 2; }
  label=${BASH_REMATCH[1]}
  commit=$(resolve "${BASH_REMATCH[2]}")
  [[ ! -e $out/$label.json ]] || { echo "Duplicate size label: $label" >&2; exit 2; }
  build "$label" "$commit"
  compare baseline "$label"
done
