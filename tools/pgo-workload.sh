#!/bin/sh
# Exercise the interpreter in the build's private working directory.
set -eu
trainer=$1
cd "$2"
env -i HOME="$PWD" PATH=/usr/bin:/bin LC_ALL=C LLVM_PROFILE_FILE="$PWD/counts-%p.profraw" \
    "$trainer" --noprofile --norc -s <<'TRAINING'
exercise() {
    local key="a$1" value="piece-$1"
    case "$key" in a*) value=${value/piece/item};; esac
    printf -v result '%s:%d' "$value" "$(($1 * 7))"
    [[ $result == *:* ]]
}
declare -a rows=()
for ((i=0;i<384;i++)); do
    exercise "$i"
    rows+=("$result")
    x=$(printf '%s' "$result")
    : "${x%:*}" "${x#*:}"
done
for v in "${rows[@]}"; do [[ $v == item* ]]; done
eval 'f() { local v=$1; printf -v out "%s" "${v##*/}"; }'
for ((i=0;i<64;i++)); do f dir/base; done
TRAINING
