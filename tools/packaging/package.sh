#!/bin/sh
# Stage the exact distribution executable under the package manager's prefix.
set -eu
binary=$1
version=$2
output=$3
test "$("$binary" --version)" = "tonari $version"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$output"
case $(uname -s) in
    Darwin)
        test "$(lipo -archs "$binary")" = arm64
        root="$work/tonari-$version"
        sh tools/stage.sh "$binary" "$root"
        cp LICENSE "$root/LICENSE"
        COPYFILE_DISABLE=1 tar -C "$work" -czf "$output/tonari-$version-macos-arm64.tar.gz" "tonari-$version"
        ;;
    Linux)
        arch=$(dpkg --print-architecture)
        case "$arch:$(uname -m)" in amd64:x86_64|arm64:aarch64) ;; *) exit 1 ;; esac
        root="$work/deb"
        sh tools/stage.sh "$binary" "$root/usr"
        install -Dm644 LICENSE "$root/usr/share/doc/tonari/copyright"
        mkdir -p "$root/DEBIAN"
        cat > "$root/DEBIAN/control" <<EOF
Package: tonari
Version: $version
Architecture: $arch
Maintainer: Tonari maintainers <sanohiro@users.noreply.github.com>
Section: shells
Priority: optional
Homepage: https://github.com/sanohiro/tonari-shell
Description: Bash-compatible shell with interactive history and completion
 Tonari runs Bash syntax and provides inline suggestions and searchable history.
EOF
        dpkg-deb --root-owner-group -Zxz --build "$root" "$output/tonari_${version}_${arch}.deb"
        ;;
    *) exit 1 ;;
esac
