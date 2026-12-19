#!/usr/bin/env bash
# Sign new RPMs before upload. On a retry, reuse the signed release assets.
set -euo pipefail
: "${GNUPGHOME:?use a dedicated signing keyring}"
root=$1/rpm
base=$2/rpm
mode=$3
shift 3
[[ $# -gt 0 && ( $mode == sign || $mode == verify ) ]]
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
key=$(gpg --batch --with-colons --list-secret-keys | awk -F: '$1=="fpr" && !seen++ {print $10}')
test -n "$key"
mkdir -p "$root"
gpg --batch --armor --export "$key" > "$root/tonari.asc"
rpm --dbpath "$work/keys" --import "$root/tonari.asc"
for package in "$@"; do
    if [[ $mode == sign ]]; then
        # rpmsign looks up a terminal for GPG only when GPG_TTY is unset, and
        # warns without one. Signing runs in batch mode and needs none.
        GPG_TTY=${GPG_TTY-} rpmsign --define "_gpg_name $key" --define "__gpg /usr/bin/gpg" \
            --define "_gpg_digest_algo sha256" --addsign "$package"
    fi
    LC_ALL=C rpmkeys --dbpath "$work/keys" --checksig --verbose "$package" | grep -E 'Signature.*: OK$'
    arch=$(rpm -qp --dbpath "$work/keys" --qf '%{ARCH}' "$package")
    case $arch in x86_64|aarch64) ;; *) exit 1 ;; esac
    repo=$root/$arch
    mkdir "$repo"
    cp "$package" "$repo/"
    createrepo_c --checksum sha256 "$repo"
    meta=$repo/repodata/repomd.xml
    gpg --batch --armor --local-user "$key" --detach-sign "$meta"
    cp "$root/tonari.asc" "$meta.key"
    cat > "$repo/tonari.repo" <<REPO
[tonari]
name=Tonari
baseurl=$base/$arch/
enabled=1
autorefresh=1
gpgcheck=1
pkg_gpgcheck=1
repo_gpgcheck=1
gpgkey=$base/tonari.asc
REPO
done
