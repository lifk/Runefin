#!/usr/bin/env bash
# Phase 1 build: Tizen .NET shell + native Rust app cdylib -> .tpk.
#
# The Rust cdylib is linked against the Tizen 6.0 rootstrap; the C surface probe is built by
# `packaging/tizen-native/build.sh native <arch>` (or supplied with SURFACE_LIB).
#
#   TIZEN_HOME=/path/to/tizen-studio DOTNET=/path/to/dotnet packaging/tizen-native/build-shell.sh [arm|aarch64]
set -euo pipefail
root=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$root/../.." && pwd)
arch=${1:-arm}
case "$arch" in
    arm)
        prefix=arm-linux-gnueabi
        rust_target=armv7-unknown-linux-gnueabi
        rootstrap=device
        ;;
    aarch64)
        prefix=aarch64-linux-gnu
        rust_target=aarch64-unknown-linux-gnu
        rootstrap=device64
        ;;
    *) echo "usage: $0 {arm|aarch64}" >&2; exit 2 ;;
esac
tizen_home=${TIZEN_HOME:-$HOME/tizen-studio}
dotnet=${DOTNET:-dotnet}
gcc=${GCC:-$tizen_home/tools/$prefix-gcc-9.2/bin/$prefix-gcc}
strip=${STRIP:-$tizen_home/tools/$prefix-gcc-9.2/bin/$prefix-strip}
sysroot=${SYSROOT:-$tizen_home/platforms/tizen-6.0/iot-headed/rootstraps/iot-headed-6.0-$rootstrap.core}
surface_lib=${SURFACE_LIB:-$root/out/librunefin_tizen-$arch.so}
[ -x "$gcc" ] || { echo "no cross GCC at $gcc (set GCC)" >&2; exit 2; }
[ -x "$strip" ] || { echo "no cross strip at $strip (set STRIP)" >&2; exit 2; }
[ -d "$sysroot" ] || { echo "no sysroot at $sysroot (set SYSROOT)" >&2; exit 2; }
[ -f "$surface_lib" ] || { echo "no C surface probe at $surface_lib (run build.sh native $arch)" >&2; exit 2; }

target_env=$(printf '%s' "$rust_target" | tr 'a-z-' 'A-Z_')
cc_env=$(printf '%s' "$rust_target" | tr '-' '_')
mkdir -p "$root/out"
(cd "$repo" &&
    env "CARGO_TARGET_${target_env}_LINKER=$gcc" \
        "CC_${cc_env}=$gcc" \
        "CFLAGS_${cc_env}=--sysroot=$sysroot" \
        "AR_${cc_env}=$(dirname "$gcc")/$prefix-ar" \
        RUSTFLAGS="-C link-arg=--sysroot=$sysroot" \
        cargo build --release --target "$rust_target" -p runefin-tizen)
runefin_lib="$repo/target/$rust_target/release/librunefin_tizen.so"
[ -f "$runefin_lib" ] || { echo "missing $runefin_lib" >&2; exit 2; }
runefin_pkg="$root/out/librunefin_app-$arch.so"
cp "$runefin_lib" "$runefin_pkg"
"$strip" --strip-unneeded "$runefin_pkg"

(cd "$root/shell" && "$dotnet" build -c Release -nologo)
tpk=$(find "$root/shell/bin/Release/tizen80" -maxdepth 1 -name 'org.runefin.app-*.tpk' -print -quit)
[ -n "$tpk" ] || { echo "dotnet did not produce a Runefin tpk" >&2; exit 2; }
python3 "$root/package_app.py" --tpk "$tpk" --arch "$arch" \
    --surface-lib "$surface_lib" --runefin-lib "$runefin_pkg" \
    --out "$root/out/org.runefin.app-$arch.tpk"
