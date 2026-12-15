# Tizen native Phase 0: toolchain, surface probe, wgpu build

Date: 2026-12-13
Status: **toolchain and probes build; not yet run on the TV** (the TV was offline at the end of
this session). Follow-up 2026-12-15: the TV is the 2023 `TQ77S93CATXXC` at 3840×2160, and its
shell reports `Linux localhost 5.4.77 … armv7l GNU/Linux`, so the first install target is the
32-bit `arm` probe (`org.runefin.probe-arm.tpk`), not `aarch64`. This is the Phase 0 work from
`docs/design-tizen-native.md`.

## Toolchain

The app shell builds on the host with .NET; the native library needs a Tizen rootstrap and cross
compiler. Tizen Studio's native package install refuses this Arch host (Ubuntu-only host
dependencies), so both live in a disposable Ubuntu 20.04 rootfs under `bubblewrap`:

```sh
curl -sSLo ubuntu-base.tar.gz \
  https://cdimage.ubuntu.com/ubuntu-base/releases/20.04/release/ubuntu-base-20.04.5-base-amd64.tar.gz
mkdir -p ubuntu-rootfs && tar -xzf ubuntu-base.tar.gz -C ubuntu-rootfs

bwrap --bind ubuntu-rootfs / --dev /dev --proc /proc \
  --ro-bind /etc/resolv.conf /etc/resolv.conf --ro-bind /etc/hosts /etc/hosts \
  --unshare-user --uid 0 --gid 0 /bin/bash

# inside: apt needs the sandbox user turned off in a user namespace
apt-get -o APT::Sandbox::User=root update
apt-get -o APT::Sandbox::User=root install -y ca-certificates curl zip unzip gettext \
  python3.8 rpm2cpio make cpio libpython3.8 libxcb-render-util0 libxcb-image0 \
  libsdl1.2debian libv4l-0 libx11-xcb1 libfontconfig1 libsm6 libncurses6 \
  libjpeg-turbo8 bridge-utils openvpn
```

Create a user (uid 1000) in the rootfs `/etc/passwd` for the installer (it refuses root), then
run the Tizen Studio 6.1 CLI installer as that user:

```sh
web-cli_Tizen_Studio_6.1_ubuntu-64.bin --accept-license /home/tizen/tizen-studio
```

The installer's GUI/JDK phase was flaky in the namespace; the CLI log ended after `Initializing
finished`. Its `tizen-sdk.zip` is intact in `~/.package-manager/run/tizensdk_*`. Unzipping that
into `~/tizen-studio` and writing the missing `sdk.info` makes the package manager work:

```
TIZEN_SDK_INSTALLED_PATH=/home/tizen/tizen-studio
TIZEN_SDK_DATA_PATH=/home/tizen/tizen-studio-data
JDK_PATH=/home/tizen/tizen-studio/jdk
```

Then:

```sh
package-manager-cli.bin install --accept-license --no-java-check \
  IOT-Headed-6.0-NativeAppDevelopment-CLI NativeToolchain-Gcc-14.2
```

This installs the Tizen 6.0 `iot-headed` rootstraps (`device`, `device64`) and the arm/aarch64
GCC 9.2 and 14.2 toolchains. The project template creator NPEs on `SharedLibrary` but writes the
source and `project_def.prop`; `tizen build-native -a arm|aarch64 -C Release` then builds the
`.so` against the 6.0 rootstrap. `-a arm` is the 32-bit `armv7` target.

## Rust cross build

The Tizen cross GCC runs on the host from the extracted SDK:

```sh
GCC=.../tools/arm-linux-gnueabi-gcc-9.2/bin/arm-linux-gnueabi-gcc
SYS=.../platforms/tizen-6.0/iot-headed/rootstraps/iot-headed-6.0-device.core
CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_LINKER=$GCC \
  RUSTFLAGS="-C link-arg=--sysroot=$SYS" \
  cargo build --release --target armv7-unknown-linux-gnueabi
```

`aarch64-unknown-linux-gnu` uses the `aarch64-linux-gnu-gcc-9.2` and the `device64` rootstrap.
Both produce an ELF shared object with only libc/libm/libdl/libpthread/libgcc dependencies. The
wgpu probe uses `wgpu 30.0.1` with `default-features = false, features = ["std", "gles",
"wgsl"]`; wgpu's GLES backend loads EGL/GLES at runtime, so the rootstrap needs no dev libraries.

wgpu 30 API notes from the probe:

- `Instance::new(InstanceDescriptor)` takes the descriptor by value.
- For GLES/Wayland the instance needs a display handle:
  `InstanceDescriptor::new_with_display_handle(Box<dyn WgpuHasDisplayHandle>)`. The wrapper must
  be `Send + Sync`; wrap the `wl_display` pointer and implement `HasDisplayHandle` with
  `DisplayHandle::borrow_raw(RawDisplayHandle::Wayland(..))`.
- `SurfaceConfiguration` needs `color_space: SurfaceColorSpace::Auto`.
- `get_current_texture()` returns `CurrentSurfaceTexture` (`Success`/`Suboptimal` carry the
  frame).
- `RenderPassColorAttachment` needs `depth_slice: None`; `RenderPassDescriptor` needs
  `multiview_mask: None`.
- Present with `queue.present(frame)`.

## The surface path

The .NET shell has an ElmSharp `Window`; its `Evas_Object*` is the native window. The C probe
gets the Wayland handles:

```c
Ecore_Evas *ee = ecore_evas_object_ecore_evas_get(window);
void *wl = ecore_evas_wayland2_window_get(ee);
void *display = ecore_wl2_display_get(ecore_wl2_window_display_get(wl));
void *surface = ecore_wl2_window_surface_get(wl);
```

The Tizen 6.0 `iot-headed` rootstrap ships the `Ecore_Wl2.h` header but not `libecore_wl2`, and
its `Ecore_Wl2.h` includes `<wayland-client.h>`, which the rootstrap also lacks. The probe
declares the C symbols itself and resolves them with `dlopen("libecore_wl2.so.1")` (falling back
to `libecore_wl.so.1` and the v1 `ecore_evas_wayland_window_get`/`ecore_wl_window_surface_get`
pair). That also tells us which ABI the TV's Tizen 9 stack has.

## Probe packaging

- The C probe is `librunefin_tizen.so` (`runefin_tizen_surface`).
- The Rust/wgpu probe is `libwgpu_probe.so` (`runefin_tizen_start`, `runefin_tizen_frame`,
  `runefin_tizen_error`).
- The .NET ElmSharp host calls the C probe, then wgpu with the two pointers, and shows a label
  only on failure; on success the wgpu clear colour is the result.
- `dotnet build -c Release` makes the `.tpk`; the two `.so`s are added to its `lib/` before
  signing. Both variants were built while the TV was offline; the 2026-12-15 check confirms
  the TV is 32-bit arm (`armv7l`), so `org.runefin.probe-arm.tpk` is the Phase 0 artifact.
  `rn-tizen install <tpk> --author ... --distributor ... --device <tv>:26201 --launch` signs
  and installs.

## Next

1. Power the TV and install `out/org.runefin.probe-arm.tpk` (the TV reports `armv7l`). A direct
   `capability:` handshake from this host closed before the banner; use the Apps2Samsung/RN CLI
   route or its tunnel when re-reading `cpu_arch` before an install.
2. Blue screen = wgpu acquired the Evas window's `wl_surface`; black or a label = read the
   error. If the Evas canvas overwrites the wgpu buffer, try the ELM GLView surface, a
   `wl_subsurface`, or an alpha window with a transparent Evas canvas.
3. Only then add the Tizen arm to Rune's embedded host (`docs/design-tizen-native.md` §4.3).
