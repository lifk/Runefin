# Tizen native Phase 0: toolchain, surface probe, wgpu build

Date: 2026-12-13
Status: **toolchain and probes build; not yet run on the TV** (the TV was offline at the end of
this session). Follow-up 2026-12-15: the TV is the 2023 `TQ77S93CATXXC` at 3840×2160, and its
shell reports `Linux localhost 5.4.77 … armv7l GNU/Linux`, so the first install target is the
32-bit `arm` probe (`org.runefin.probe-arm.tpk`), not `aarch64`. The Phase 1 host seam also
cross-builds for armv7 against the Tizen 6.0 rootstrap (`cargo build --release --target
armv7-unknown-linux-gnueabi -p runefin-tizen`), and `build-shell.sh arm` packages
`org.runefin.app-arm.tpk` with the .NET shell and both native libraries; the fork follow-up
`9dc03a67e` widens `rune-media` dmabuf metadata for 32-bit Linux. Both the arm probe and the
Phase 1 shell TPK installed and launched on the S90C through `rn-tizen install --device
<tv>:26201 --launch`; the screen result still needs a visual check. This is the Phase 0 work
from `docs/design-tizen-native.md`.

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

## Follow-up 2026-12-15: first Runefin frame path on the S90C

The screen was inspected through Vetro's root `/exec` endpoint (`http://<tv>:8099/exec`),
which lets the host run commands on the TV and read the app's staging/error files; the
remaining checks do not need a photo of the TV.

What blocked the first shell builds, in order:

1. `ecore_evas_object_ecore_evas_get(window)` returned NULL; it is only for
   `ecore_evas_object_image_new`. The working path is
   `evas_object_evas_get(win)` → `ecore_evas_ecore_evas_get(evas)` →
   `ecore_evas_wayland2_window_get`, then `ecore_wl2_display_get`
   and `ecore_wl2_window_surface_get`. This fixed `surface code=-1`.
2. `runefin`'s `tizen` feature did not enable Rune's GLES backend, and Tizen has no Vulkan
   driver: the wgpu instance had no backends to create a surface on. `tizen = ["rune/gles"]`
   plus selecting `RUNE_GPU_BACKEND=gl` fixes that. `.NET`'s
   `Environment.SetEnvironmentVariable` only changes the managed environment and is invisible to
   native `getenv`; the variable is set with `std::env::set_var` in `runefin_tizen_start`.
3. Rune's desktop `LayerHost` created EGL without a Linux display handle. Rune fork
   `a0ea2a293` adds `rune::embed::set_linux_display_handle` for a raw host-owned display
   connection and binds GLES instances to it; `runefin-tizen` registers the `wl_display` before
   starting the host and clears it on stop/failure.
4. Tizen 9's Bifrost EGL client extensions are `EGL_EXT_client_extensions EGL_EXT_platform_base
   EGL_KHR_client_get_all_proc_addresses` (no `EGL_EXT_platform_wayland`). `eglGetDisplay(NULL)`
   initializes EGL 1.5 but exposes only 28 pbuffer configs (`win=0`). Passing the raw
   `wl_display` pointer to `eglGetDisplay` gives the real display: EGL 1.5, 28 configs, 16 with
   `EGL_WINDOW_BIT` (16 ES2/ES3 window configs), 28 pbuffer, 28 `EGL_NATIVE_RENDERABLE`.
   Rune fork `4a7bd4567`/`21e0bc817` accept window-only configs on Wayland, and `5f7e95202`
   makes `wgpu-hal` use `eglGetDisplay(wl_display)` on Wayland when the platform extension is
   unavailable.

On the TV the shell reports `surface=0`, `runefin_tizen_start=0` and `running`, stays alive
in the foreground, and renders the Runefin login screen. Input first appeared broken or
delayed by ~20 s: logging key callbacks and frame durations showed each frame blocks in GLES
present for ~20 ms while `EcoreAnimator` wanted a tick every 1/60 s; the always-overdue
animator kept Ecore from polling Evas's input fd, so key events only drained after a long
pause. Switching the frame driver to a zero-interval `EcoreMainloop.AddTimer` restored
input delivery to the main loop (measured ~0.1 s end-to-end through Vetro's key injection).
`window.PullUp()`/`window.Active()` keep keyboard focus on show/resume. Still to check:
D-pad/Back input through the real remote, in-app keyboard typing, frame pacing
(`RUNE_FRAME_LOG` / frame timing) and AVPlay. The old probe (`blue`) and spike packages remain
installed on the TV from earlier tests.

## Next

1. Visually confirm the Runefin connect screen on the S90C, then exercise Home, detail, library,
   D-pad/Back and 60 fps checks in `docs/design-tizen-native.md` §4.3–4.5.
2. Start Phase 2: `player_tizen` over AVPlay and the video hole/compositing contract.
