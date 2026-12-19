# These Bash archives match the GNU tests used by the distribution audits.
download_bash() {
  local version=$1 hash=$2 path=$3
  curl --retry 3 -fsSL "https://ftpmirror.gnu.org/bash/bash-$version.tar.gz" -o "$path" ||
    curl --retry 3 -fsSL "https://ftp.gnu.org/gnu/bash/bash-$version.tar.gz" -o "$path"
  echo "$hash  $path" | shasum -a 256 -c -
}
version=5.2.37
digest=9599b22ecd1d5787ad7d3b7bf0c59f312b3396d1e281175dd1f8a4014da621ff

# Keep the reference identical on distribution and macOS hosts.
build_reference_bash() (
  set -eu
  local root=$1 manifest=$2
  mkdir -p "$root"
  cd "$root"
  download_bash 5.3 0d5cd86965f869a26cf64f4b71be7b96f90a3ba8b3d74e27e8e9d9d5550f31ba bash.tar.gz
  tar xzf bash.tar.gz
  curl -fsSL --parallel --retry 3 --max-time 120 \
    'https://ftp.gnu.org/gnu/bash/bash-5.3-patches/bash53-[001-020]' -o 'bash53-#1'
  shasum -a 256 -c "$manifest"
  for patchfile in bash53-???; do patch -s -d bash-5.3 -p0 < "$patchfile"; done
  cd bash-5.3
  # GNU Bash's own compiler warnings are not ours to fix. Keep them in a log
  # and show its end only when the build fails.
  if ! { ./configure --without-bash-malloc --disable-nls &&
    make -s -j"$(getconf _NPROCESSORS_ONLN)"; } > ../build.log 2>&1; then
    tail -n 60 ../build.log >&2
    exit 1
  fi
  ./bash --version
)
