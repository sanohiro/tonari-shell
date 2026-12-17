#!/usr/bin/env bash
# Test a disposable copy. Never upload packages signed by the CI test key.
set -euo pipefail
version=$1
arch=$(uname -m)
work=$(mktemp -d)
export GNUPGHOME=$work/keys
mkdir -m700 "$GNUPGHOME"
trap 'gpgconf --kill gpg-agent; rm -rf "$work"' EXIT
gpg --batch --passphrase '' --quick-generate-key 'Tonari package test' rsa3072 sign 1d
cp "release/tonari-$version-1.$arch.rpm" "$work/"
tools/packaging/rpm-repository.sh "$work/pages" file:///srv sign "$work"/*.rpm
digest=$(sha256sum "$BINARY" | cut -d' ' -f1)
for image in \
    fedora:45@sha256:a7d72ba2745b100a3351087472e5ee7b2450af7cf331e7673007e3817612839c \
    opensuse/leap:16.0@sha256:4aabe81160354b70500ec91944ae99f8cbc6686a1846b58691e10995baeda9f8 \
    opensuse/tumbleweed@sha256:3b13a4d1f53e2446c2c635e014be76bf8d7a12be7a7c0461e50b7b6be8fe7c8a
do
    docker run --rm --network none -i -v "$work/pages:/srv:ro" "$image" \
        bash -es -- "$version" "$arch" "$digest" <<'CHECK'
repo=/srv/rpm/$2/tonari.repo
if command -v dnf >/dev/null; then
    cp "$repo" /etc/yum.repos.d/
    dnf -y --repo=tonari install tonari
else
    cp "$repo" /etc/zypp/repos.d/
    zypper -n --gpg-auto-import-keys refresh tonari
    zypper -n --no-refresh install --repo tonari tonari
fi
test "$(tonari --version)" = "tonari $1"
test "$(tonari --noprofile --norc -c 'a=(6 7); echo $((a[0]*a[1]))')" = 42
test "$(/usr/libexec/tonari/bash --login -c 'tonari --version')" = "tonari $1"
test "$(readlink /usr/bin/tonari)" = ../libexec/tonari/bash
echo "$3  /usr/libexec/tonari/bash" | sha256sum -c -
rpm -V tonari
rpm -e tonari
test ! -L /usr/bin/tonari
test ! -e /usr/libexec/tonari/bash
CHECK
done
