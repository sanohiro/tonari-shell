#!/bin/sh
# Exercise the interpreter in the build's private working directory.
set -eu
trainer=$1
cd "$2"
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
printf '%s\n' "${#rows[@]}/${rows[0]}/${rows[383]}/$x/$out"
TRAINING
if ! printf '%s\n' '384/item-0:0/item-383:2681/item-383:2681/base' | cmp -s - training-output; then
    echo 'Release training produced unexpected shell results.' >&2
    exit 1
fi
