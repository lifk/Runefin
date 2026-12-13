#!/usr/bin/env bash
# Phase 0 build steps. Two subcommands because the Tizen CLI and the Rust/dotnet tools are not
# always in one environment: run `native` where `tizen` is (the Tizen SDK or its chroot), then
# `app` on the host that has cargo and dotnet.
#
#   ./build.sh native arm|aarch64   # tizen build-native -> out/librunefin_tizen-<arch>.so
#   ./build.sh app    arm|aarch64   # cargo wgpu + dotnet host + tpk -> out/org.runefin.probe-<arch>.tpk
#
# TIZEN_HOME points at the SDK; GCC and SYSROOT override the derived paths for `app`.
set -euo pipefail
root=$(cd "$(dirname "$0")" && pwd)
step=${1:-}
arch=${2:-arm}
case "$arch" in
    arm)
        tizen_arch=arm
        prefix=arm-linux-gnueabi
        rust_target=armv7-unknown-linux-gnueabi
        rootstrap=device
        ;;
    aarch64)
        tizen_arch=aarch64
        prefix=aarch64-linux-gnu
        rust_target=aarch64-unknown-linux-gnu
        rootstrap=device64
        ;;
    *) echo "usage: $0 {native|app} {arm|aarch64}" >&2; exit 2 ;;
esac
tizen_home=${TIZEN_HOME:-$HOME/tizen-studio}
gcc=${GCC:-$tizen_home/tools/$prefix-gcc-9.2/bin/$prefix-gcc}
sysroot=${SYSROOT:-$tizen_home/platforms/tizen-6.0/iot-headed/rootstraps/iot-headed-6.0-$rootstrap.core}
dotnet=${DOTNET:-dotnet}
mkdir -p "$root/out"

case "$step" in
    native)
        command -v tizen >/dev/null || {
            echo "tizen is not on PATH; run this inside the Tizen SDK/chroot" >&2
            exit 2
        }
        (cd "$root/native" && tizen build-native -a "$tizen_arch" -C Release)
        cp "$root/native/Release/librunefin_tizen.so" "$root/out/librunefin_tizen-$arch.so"
        echo "wrote $root/out/librunefin_tizen-$arch.so"
        ;;
    app)
        [ -x "$gcc" ] || { echo "no cross GCC at $gcc (set GCC)" >&2; exit 2; }
        [ -d "$sysroot" ] || { echo "no sysroot at $sysroot (set SYSROOT)" >&2; exit 2; }
        [ -f "$root/out/librunefin_tizen-$arch.so" ] || {
            echo "run '$0 native $arch' first: no out/librunefin_tizen-$arch.so" >&2
            exit 2
        }
        target_env=$(printf '%s' "$rust_target" | tr 'a-z-' 'A-Z_')
        (cd "$root/wgpu" &&
            env "CARGO_TARGET_${target_env}_LINKER=$gcc" \
                RUSTFLAGS="-C link-arg=--sysroot=$sysroot" \
                cargo build --release --target "$rust_target")
        cp "$root/wgpu/target/$rust_target/release/libwgpu_probe.so" \
            "$root/out/libwgpu_probe-$arch.so"

        (cd "$root/host" && "$dotnet" build -c Release -nologo)
        tpk=$(find "$root/host/bin/Release/tizen80" -maxdepth 1 -name '*.tpk' -print -quit)
        python3 "$root/package.py" --tpk "$tpk" --arch "$arch" \
            --c-lib "$root/out/librunefin_tizen-$arch.so" \
            --wgpu-lib "$root/out/libwgpu_probe-$arch.so" \
            --out "$root/out/org.runefin.probe-$arch.tpk"
        ;;
    *) echo "usage: $0 {native|app} {arm|aarch64}" >&2; exit 2 ;;
esac
