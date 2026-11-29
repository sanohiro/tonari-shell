#!/bin/sh
# Exercise the interpreter in the build's private working directory.
set -eu
trainer=$1
cd "$2"
# Give the trainer a small collection of mixed-script pathnames.
mkdir catalog
i=0
while [ "$i" -lt 144 ]; do
    case $((i % 3)) in 0) part=tool ;; 1) part=設定 ;; 2) part=écran ;; esac
    : > "catalog/$part-$i.conf"
    i=$((i + 1))
done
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
# Build and reuse an option map from a directory, as configuration loaders do.
LC_COLLATE=en_US.UTF-8
declare -A opts=()
for path in catalog/*.conf; do
    name=${path##*/}
    opts["${name%.conf}"]=$name
done
for ((pass=0; pass<12; pass++)); do
    joined="${opts[*]}"
    [[ $joined == *tool-0.conf* && $joined == *設定-1.conf* ]] || exit 1
done
printf '%s\n' "${#rows[@]}/${rows[0]}/${rows[383]}/$x/$out"
TRAINING
if ! printf '%s\n' '384/item-0:0/item-383:2681/item-383:2681/base' | cmp -s - training-output; then
    echo 'Release training produced unexpected shell results.' >&2
    exit 1
fi
