#!/bin/sh
# Build the distribution executable. --host-toolchain uses the installed Rust std.
# Remaining arguments go to Cargo.
set -eu
case ${TMPDIR:-} in
    ''|/*) ;;
    *) export TMPDIR="$PWD/$TMPDIR" ;;
esac
cd "$(dirname "$0")/.."

# musl 1.2.4 added packed relocations to its static PIE startup code.
# Unknown or older archives can use ordinary relocations.
supports_relr() {
    ar p "$1" version.lo 2>/dev/null | strings | awk -F. '
        /^[0-9]+\.[0-9]+\.[0-9]+($|[-+_])/ {
            ok = ($1 > 1 || ($1 == 1 && ($2 > 2 || ($2 == 2 && $3 + 0 >= 4))))
            exit
        }
        END { exit !ok }'
}

# Cargo gives encoded flags precedence over RUSTFLAGS. Preserve argument
# boundaries in the caller's encoded flags when adding the release options.
if [ "${CARGO_ENCODED_RUSTFLAGS+x}" = x ]; then
    unset RUSTFLAGS
fi
run_cargo() {
    if [ "${CARGO_ENCODED_RUSTFLAGS+x}" = x ] || [ -n "${profile:-}" ]; then
        separator=$(printf '\037')
        for flag in $RUSTFLAGS; do
            CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS:+$CARGO_ENCODED_RUSTFLAGS$separator}$flag"
        done
        if [ -n "${profile:-}" ]; then
            CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS:+$CARGO_ENCODED_RUSTFLAGS$separator}-Cprofile-use=$profile"
        fi
        export CARGO_ENCODED_RUSTFLAGS
    fi
    cargo "$@"
}

distribution=yes
profile=
training=no
use_pgo=no
if [ "${1-}" = --host-toolchain ]; then
    distribution=no
    shift
elif [ "${1-}" = --pgo-trainer ]; then
    training=yes
    RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-Cprofile-generate"
    shift
fi
# Use Cargo's requested directory for the final executable and the script's checks.
expect_target=no
for argument do
    shift
    if [ "$expect_target" = yes ]; then
        CARGO_TARGET_DIR=$argument
        export CARGO_TARGET_DIR
        expect_target=no
        continue
    fi
    case "$argument" in
        --target-dir) expect_target=yes ;;
        --target-dir=*) CARGO_TARGET_DIR=${argument#*=}; export CARGO_TARGET_DIR ;;
        --) echo "Pass Cargo build options directly; rustc arguments use RUSTFLAGS." >&2; exit 2 ;;
        *) set -- "$@" "$argument" ;;
    esac
done
if [ "$expect_target" = yes ]; then
    echo "--target-dir requires a directory." >&2
    exit 2
fi
host=$(rustc -vV | sed -n 's/^host: //p')
case "$host:$distribution" in
    aarch64-apple-darwin:yes|aarch64-*-linux-*:yes|x86_64-*-linux-*:yes)
        # Cargo requires nightly to compile std with the application's release profile.
        toolchain=nightly-2026-11-20
        case "$host" in
            *-apple-darwin) target=$host ;;
            *) target=${host%%-*}-unknown-linux-musl ;;
        esac
        components="--component rust-src"
        case "$target" in
            aarch64-apple-darwin|x86_64-unknown-linux-musl)
                use_pgo=yes
                components="$components --component llvm-tools-preview"
                ;;
        esac
        install="rustup toolchain install $toolchain --profile minimal $components --target $target"
        compiler=$(rustup which --toolchain "$toolchain" rustc 2>/dev/null) || {
            echo "For a distribution build, run: $install" >&2
            echo "To use the installed compiler and prebuilt std, pass --host-toolchain." >&2
            exit 1
        }
        export PATH="${compiler%/*}:$PATH" RUSTUP_TOOLCHAIN="$toolchain"
        host=$(rustc -vV | sed -n 's/^host: //p')
        if [ ! -f "$(rustc --print sysroot)/lib/rustlib/src/rust/library/std/Cargo.toml" ] ||
            [ ! -d "$(rustc --print target-libdir --target "$target")" ]; then
            echo "Install the distribution build components: $install" >&2
            exit 1
        fi
        ;;
esac
# Cargo resolves configuration relative to the workspace and its ancestors.
# Query its effective directory with the same manifest and config overrides.
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
    CARGO_TARGET_DIR=$(python3 - "$@" <<'METADATA'
import json
import subprocess
import sys

options = []
arguments = iter(sys.argv[1:])
for argument in arguments:
    if argument in ("--config", "--manifest-path"):
        value = next(arguments, None)
        if value is None:
            sys.exit(f"{argument} requires a value")
        options.extend((argument, value))
    elif argument.startswith(("--config=", "--manifest-path=")):
        options.append(argument)
result = subprocess.check_output(["cargo", "metadata", "--no-deps", "--format-version=1", *options])
print(json.loads(result)["target_directory"])
METADATA
    )
    export CARGO_TARGET_DIR
fi
# Use the measured release optimization level in both native PGO stages.
if [ "$use_pgo" = yes ]; then
    export CARGO_PROFILE_RELEASE_OPT_LEVEL=${CARGO_PROFILE_RELEASE_OPT_LEVEL:-s}
fi
# Use the same native flags and Cargo options for the trainer and release.
# Each trainer and its counters are private to this invocation.
if [ "$use_pgo" = yes ] && [ "$training" = no ]; then
    profile_work=$(mktemp -d "${TMPDIR:-/tmp}/tonari-pgo.XXXXXXXX")
    trap 'rm -rf "$profile_work"' EXIT
    trap 'exit 1' HUP INT TERM
    merged=$profile_work/workload.profdata
    if [ -n "${TONARI_PGO_PROFILE:-}" ]; then
        cp "$TONARI_PGO_PROFILE" "$merged"
    else
        profiler="$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata"
        if [ ! -x "$profiler" ]; then
            echo "Install the distribution build components: $install" >&2
            exit 1
        fi
        CARGO_TARGET_DIR="$profile_work/build" sh tools/build-release.sh --pgo-trainer "$@" >&2
        sh tools/pgo-workload.sh "$profile_work/build/$target/release/tonari" "$profile_work"
        "$profiler" merge -o "$merged" "$profile_work"/*.profraw
    fi
    # Preserve exactly the profile used for this binary. A new training run
    # can observe a different distribution of hash-table probes.
    profile_dir=${CARGO_TARGET_DIR:-target}/release-profiles/$target
    mkdir -p "$profile_dir"
    profile_dir=$(cd "$profile_dir" && pwd -P)
    case "$host" in
        *-apple-darwin) digest=$(shasum -a 256 "$merged") ;;
        *) digest=$(sha256sum "$merged") ;;
    esac
    profile=$profile_dir/${digest%% *}.profdata
    if [ ! -f "$profile" ]; then
        temp_profile=$(mktemp "$profile_dir/.profile.XXXXXXXX")
        cp "$merged" "$temp_profile"
        mv -f "$temp_profile" "$profile"
    fi
    echo "Using release profile $profile" >&2
fi
case "$host" in
    aarch64-apple-darwin)
        tuning='-C link-arg=-Wl,-dead_strip_dylibs -C target-cpu=apple-m1 -C llvm-args=--enable-machine-outliner=conservative-pgo -C llvm-args=--outliner-benefit-threshold=56'
        ;;
    aarch64-*-linux-gnu|aarch64-*-linux-musl)
        tuning='-C target-cpu=generic'
        ;;
    x86_64-*-linux-gnu|x86_64-*-linux-musl)
        # Debian's amd64 package must also start on pre-AVX2 machines.
        case ${TONARI_AMD64_BASELINE:-v3} in
            v3) tuning='-C target-cpu=x86-64-v3' ;;
            generic) tuning='-C target-cpu=x86-64' ;;
            *) echo "Expected TONARI_AMD64_BASELINE=v3 or generic" >&2; exit 2 ;;
        esac
        ;;
    *)
        printf '%s\n' "No measured release profile for $host" >&2
        exit 1
        ;;
esac

if [ "$distribution" = yes ]; then
    # Keep Display and explicit panic messages in releases. Source locations,
    # derived Debug formatting and std's backtrace support are development aids.
    tuning="$tuning -Zon-broken-pipe=inherit --cfg tonari_inherit_sigpipe -Zlocation-detail=none -Zfmt-debug=none"
    set -- -Zbuild-std=std,panic_abort -Zbuild-std-features=optimize_for_size "$@"
fi
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }$tuning"
case "$host" in
    *-apple-darwin)
        binary="${CARGO_TARGET_DIR:-target}/release/tonari"
        if [ "$distribution" = yes ]; then
            set -- --target "$host" "$@"
            binary="${CARGO_TARGET_DIR:-target}/$host/release/tonari"
        fi
        run_cargo build --release --locked "$@"
        if [ "$(lipo -archs "$binary")" != arm64 ] ||
            [ "$(otool -L "$binary" | awk 'NR > 1 {print $1}')" != /usr/lib/libSystem.B.dylib ]; then
            echo "Expected a macOS arm64 executable linked only to libSystem: $binary" >&2
            exit 1
        fi
        if [ "$distribution" = yes ] && otool -l "$binary" | grep -Eq 'segname +__DWARF$'; then
            echo "Distribution executable contains DWARF debug information: $binary" >&2
            exit 1
        fi
        if [ "$use_pgo:$training" = yes:no ] && otool -l "$binary" | grep -q 'sectname __llvm_prf_'; then
            echo "Distribution executable contains profile counters: $binary" >&2
            exit 1
        fi
        codesign --verify --strict "$binary"
        ;;
    *-linux-*)
        target=$host
        case "$host" in
            *-gnu) target="${host%%-*}-unknown-linux-musl" ;;
        esac
        libdir=$(rustc --print target-libdir --target "$target")
        if [ ! -d "$libdir" ]; then
            echo "Install the Rust target first: rustup target add $target" >&2
            exit 1
        fi
        export RUSTFLAGS="$RUSTFLAGS -C target-feature=+crt-static -C force-unwind-tables=no"
        set -- --release --locked --target "$target" "$@" --
        if [ "$distribution" = yes ] && [ "$target" = aarch64-unknown-linux-musl ]; then
            # Share repeated instruction sequences in the final LTO build.
            # Keep the generic CPU baseline and the release optimization level.
            set -- "$@" -C llvm-args=--enable-machine-outliner=always \
                -C llvm-args=--outliner-benefit-threshold=512
        fi
        crt=$libdir/self-contained
        if [ -f "$crt/libc.a" ]; then
            # Rustup supplies both the linker and the target's musl runtime.
            lld=$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld
            set -- "$@" -C "linker=$lld" -C link-arg=--icf=all
            if supports_relr "$crt/libc.a"; then
                set -- "$@" -C link-arg=-z -C link-arg=pack-relative-relocs
            fi
            case "$target" in
                aarch64-*)
                    # This rustc target defaults to crt1.o (fixed address).
                    # Use musl's self-relocating startup for a static PIE.
                    set -- "$@" -C link-self-contained=no -L "native=$crt" \
                        -C link-arg=-pie -C link-arg=--no-dynamic-linker \
                        -C "link-arg=$crt/rcrt1.o" -C "link-arg=$crt/crti.o" \
                        -C "link-arg=$crt/crtbeginS.o" -C "link-arg=$crt/crtendS.o" -C "link-arg=$crt/crtn.o"
                    ;;
                *) set -- "$@" -C link-self-contained=yes ;;
            esac
        else
            # Alpine's native toolchain supplies the musl objects through cc.
            if [ "$target" != "$host" ]; then
                echo "Missing musl runtime in $crt for $target" >&2
                exit 1
            fi
            flags=-Wl,--icf=all
            if supports_relr "$(cc -print-file-name=libc.a)"; then
                flags=$flags,-z,pack-relative-relocs
            fi
            set -- "$@" -C link-arg=-fuse-ld=lld -C "link-arg=$flags"
        fi
        if [ "$training" = yes ]; then
            # LLVM's instrumentation runtime uses __popcountdi2. The pinned target's
            # compiler-builtins archive provides it even with the rebuilt minimal std.
            for runtime in "$libdir"/libcompiler_builtins-*.rlib; do
                set -- "$@" -C "link-arg=$runtime"
                break
            done
        fi
        run_cargo rustc "$@"
        binary="${CARGO_TARGET_DIR:-target}/$target/release/tonari"
        if command -v objcopy >/dev/null 2>&1; then
            objcopy --remove-section=.comment "$binary"
        fi
        case "$target" in
            x86_64-*) machine='Advanced Micro Devices X86-64' ;;
            aarch64-*) machine='AArch64' ;;
        esac
        headers=$(LC_ALL=C readelf -hSlWd "$binary")
        if ! printf '%s\n' "$headers" | grep -Eq "Machine: +$machine$" ||
            ! printf '%s\n' "$headers" | grep -Eq 'FLAGS_1.*PIE' ||
            printf '%s\n' "$headers" | grep -Eq 'INTERP|\(NEEDED\)'; then
            echo "Expected a $machine static PIE with no shared libraries: $binary" >&2
            exit 1
        fi
        if [ "$use_pgo:$training" = yes:no ] && printf '%s\n' "$headers" | grep -q '__llvm_prf_'; then
            echo "Distribution executable contains profile counters: $binary" >&2
            exit 1
        fi
        if [ "$distribution" = yes ] &&
            printf '%s\n' "$headers" | grep -Eq '\] +(\.symtab |\.z?debug_)'; then
            echo "Distribution executable contains symbols or debug sections: $binary" >&2
            exit 1
        fi
        ;;
esac
printf '%s\n' "$binary"
