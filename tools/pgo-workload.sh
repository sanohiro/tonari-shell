#!/bin/sh
# Exercise the interpreter in the build's private working directory.
set -eu
trainer=$1
cd "$2"
(
    echo '{'
    idx=0
    while [ "$idx" -lt 180 ]; do
        printf 'helper_%s() { local value=$1; case "$value" in */*) value=${value##*/};; esac; printf -v last "%%s" "$value"; }\n' "$idx"
        printf 'setting_%s="value %s"\n' "$idx" "$idx"
        idx=$((idx+1))
    done
    echo '}'
) > settings.sh
env -i HOME="$PWD" PATH=/usr/bin:/bin LC_ALL=C LLVM_PROFILE_FILE="$PWD/counts-%p.profraw" \
    "$trainer" --noprofile --norc -s > training-output <<'TRAINING'
exercise() {
    local key="a$1" value="piece-$1"
    case "$key" in a*) value=${value/piece/item};; esac
    printf -v result '%s:%d' "$value" "$(($1 * 7))"
    [[ $result == *:* ]]
}
declare -a rows=()
for ((i=0;i<384;i++)); do
    exercise "$i" || exit 1
    rows+=("$result")
    x=$(printf '%s' "$result")
    : "${x%:*}" "${x#*:}"
done
for v in "${rows[@]}"; do [[ $v == item* ]] || exit 1; done
eval 'f() { local v=$1; printf -v out "%s" "${v##*/}"; }'
for ((i=0;i<64;i++)); do f dir/base; done
for ((pass=0;pass<4;pass++)); do
    . ./settings.sh
    helper_72 path/name
    [[ $last == name ]] || exit 1
done
declare -A options=([color]=always [mode]=UTF-8)
for word in '日本語' 'hello' '🚀'; do
    printf -v quoted '%q' "$word"
    [[ ${#word} -gt 0 && $quoted != '' ]] || exit 1
done
# Match mixed-case package names and normalize paths from a configuration list.
shopt -s nocasematch extglob
for entry in "${rows[@]}"; do
    package="Build-${entry}:Release"
    case $package in build-*[0-9]*:release) : ;; *) exit 1 ;; esac
    path="cache//${entry}//objects"
    path=${path//\//_}
    package=${package//+([0-9])/n}
done
# Normalize a batch of package identifiers and combine the current keyed values.
declare -A packages=()
for ((i=0;i<256;i++)); do packages["pkg-$i"]="version-$i"; done
for ((pass=0;pass<24;pass++)); do
    normalized=("${rows[@]//+([0-9])/n}")
    combined="${packages[*]}"
    [[ ${normalized[0]} == item-n:n && ${#combined} -gt 2000 ]] || exit 1
done
compgen -W 'help history hostname hash head' h >/dev/null
export -p >/dev/null
printf '%s\n' "${#rows[@]}/${rows[0]}/${rows[383]}/$x/$out"
TRAINING
if ! printf '%s\n' '384/item-0:0/item-383:2681/item-383:2681/base' | cmp -s - training-output; then
    echo 'Release training produced unexpected shell results.' >&2
    exit 1
fi
