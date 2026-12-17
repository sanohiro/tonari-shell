#!/usr/bin/env bash
# Use the same payload, notices and baseline CPU as the native Debian package.
set -euo pipefail
deb=$1
out=$2
version=$(dpkg-deb -f "$deb" Version)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
case $(dpkg-deb -f "$deb" Architecture) in
    amd64) arch=x86_64 ;;
    arm64) arch=aarch64 ;;
    *) exit 1 ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
dpkg-deb -x "$deb" "$work/stage"
python3 tools/ci/release-size.py check Linux "$work/stage/usr/libexec/tonari/bash"
rpmbuild -bb --target "$arch" --define "_topdir $work" \
    --define "_sourcedir $work/stage" --define "tonari_version $version" tools/packaging/tonari.spec
mkdir -p "$out"
cp "$work/RPMS/$arch/tonari-$version-1.$arch.rpm" "$out/"
