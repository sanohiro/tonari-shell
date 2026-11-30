#!/bin/sh
# pool/ contains the Debian packages. GNUPGHOME contains the archive signing key.
set -eu
cd "$1"
uri=$2
: "${GNUPGHOME:?use a dedicated signing keyring}"
dist=dists/stable
mkdir -p "$dist"
for arch in amd64 arm64; do
    index="$dist/main/binary-$arch"
    mkdir -p "$index"
    dpkg-scanpackages --multiversion --arch "$arch" pool /dev/null > "$index/Packages"
    gzip -n -9 -c "$index/Packages" > "$index/Packages.gz"
done
# Keep temporary output outside dists/stable so Release does not index itself.
apt-ftparchive -o APT::FTPArchive::Release::Origin=Tonari \
    -o APT::FTPArchive::Release::Label=Tonari \
    -o APT::FTPArchive::Release::Suite=stable -o APT::FTPArchive::Release::Codename=stable \
    -o 'APT::FTPArchive::Release::Architectures=amd64 arm64' \
    -o APT::FTPArchive::Release::Components=main release "$dist" > Release.tmp
mv Release.tmp "$dist/Release"
gpg --batch --yes --clearsign --output "$dist/InRelease" "$dist/Release"
gpg --batch --yes --armor --detach-sign --output "$dist/Release.gpg" "$dist/Release"
gpg --batch --armor --export-options export-minimal --export > tonari.asc
{
    printf 'Types: deb\nURIs: %s\nSuites: stable\nComponents: main\nArchitectures: amd64 arm64\nSigned-By:\n' "$uri"
    sed -e 's/^$/./' -e 's/^/ /' tonari.asc
} > tonari.sources
