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

## Follow-up 2026-12-15: keyboard lanes, scaling and idle frames

The login and Home screens render and the in-app keyboard's D-pad row/lane navigation works
through Rune's directional focus; a Runtime test covers A → Down → Z → Up → A and Right → A → S.

Two S90C-host issues showed up after login (slow UI, pixelated artwork):

1. **Wrong first size and scale.** `Window.Geometry` is 1x1 during `OnCreate` until the TV
   realizes the full-screen window, so the shell started Rune with `width=1, height=1, scale=1`.
   The following resize updated the size but not the scale: `runefin_tizen_resize` kept the
   host's `scale` and the embedded host never runs Rune's `on_window_geometry`, so the runtime
   stayed at `env.scale=1` and `image_scale=1`. The app therefore requested 360 px posters and
   1280 px backdrops for a 1080p surface (the TV cache held 42 keys at 360 and 42 new keys at
   540). The shell now falls back to `Window.ScreenSize` for the first config, passes `scale`
   with every resize, and `runefin_tizen_resize` updates both the Rune viewport/scale and the
   app's art scale (1920x1080 / 720 = 1.5, so posters request 540 and backdrops 1920).
2. **Continuous presenting while idle.** Every zero-interval timer tick called `LayerHost::frame()`,
   which always acquires and presents a drawable (~20 ms in GLES present); the process stayed
   busy and the GPU/CPU were always rendering even on a static screen. `runefin_tizen_frame`
   now returns the milliseconds until the next check and renders only when input/resize made
   the host dirty, Rune reports `animating`, a `wake_after_secs` deadline is due, or a Rune
   worker called the waker. The shell schedules an `Ecore` timer with that delay (50 ms idle
   poll, immediate timer on key/resize). On the S90C the process settles to 0% CPU with all
   render threads asleep after the initial Home image decode burst, while key injection wakes
   it again.

## Performance profiling on the S90C (2026-12-16)

The slow screen was the movie detail page, not the renderer as a whole:

- Blank frame: ~11 ms; login screen: ~16.4 ms/frame steady (60 fps).
- Detail page with the backdrop and gradients only: ~10.6 ms.
- Adding the Back `frosted_pill` (which uses `backdrop_blur(12)`): ~102 ms; removing that
  blur drops plain key-updated frames to ~11–35 ms, so the one backdrop-blur pass cost
  ~80–90 ms.
- Removing `readable_text`'s `.blur(2.0)` shadow layer saved ~24 ms on animated frames.
- Even without the Back blur, spring animation frames still measured ~175–238 ms before the
  text-shadow change; the remaining full-scene redraw cost needs another measurement after
  both effect changes are installed.

Prepared for the next TV round:

- `runefin_tizen_start` enables Rune's system Reduce Transparency mode, removing backdrop
  blur passes without changing desktop/web snapshots.
- On the `tizen` feature, `frosted`/`frosted_pill` skip backdrop blur and use stronger
  translucent fills; `readable_text` uses a flat offset shadow copy instead of a blur layer.
- The existing Settings → Reduced motion row now calls `cx.reduced_motion(s.reduce_motion)`,
  so the TV can be tested with spring/travel transitions landing instantly if animated
  redraws remain over budget.
- Next checks: rebuild/install the arm TPK, re-measure detail-page key and animation frames,
  verify text/pill legibility, and toggle Reduced motion on the TV as the fallback comparison.
  If animated detail redraws are still >50 ms after both changes, isolate the remaining
  hero/section layers (shadows, poster rows, or offscreen sections) before deciding whether a
  lightweight renderer path is justified.

### Pixelated artwork: missing Rune JPEG feature

The "every image is super pixelated" symptom had a separate, deterministic cause:
`crates/runefin/Cargo.toml` built Rune with `default-features = false` and only
`embedded-fonts`, `svg`, `png`, `media` — no `jpeg`. Jellyfin posters/backdrops are JPEG, so
Rune's `ImageCache::load` resolved them as `JPEG images need rune's jpeg feature`, while
Runefin's own 27×17 placeholder wash (decoded with the `image` crate) still existed and was
drawn. Every card/backdrop was therefore the tiny blurred placeholder stretched over the box.
`cargo tree -p runefin-tizen -e features -i rune-image` showed only `png` and `svg`.
Enabling `rune/jpeg` adds `zune-jpeg` to Rune's native dependency graph (already in the lock
via the app's `image` crate), and `image::tests::rune_decodes_a_fetched_jpeg` guards the
feature so a future dependency trim cannot silently regress it.

## Phase 2 player wiring started (2026-12-16)

Initial AVPlay plumbing is in place while the TV is offline:

- `runefin::tizen` now defines a safe `TizenPlayer` / `TizenPlayerBackend` seam and a
  validated video-rect handoff from the in-app view.
- `crates/runefin-tizen/src/player.rs` loads `libcapi-media-player` via `dlopen`/`dlsym`,
  creates and prepares the player on the UI thread, registers callbacks that wake Rune, maps
  play/pause/seek/rate/volume/mute/track/duration/position/error/completion, and updates the
  AVPlay `DST_ROI` display rect from the in-app layout while keeping the surface polled at
  10 Hz during playback.
- The shell sets `window.Alpha = true` and hands `window.Handle` to the library. The Tizen
  in-app view draws no black root fill and omits the Rune `NativeSurface`; it reports the
  laid-out video rect instead. The host requests a transparent Rune swapchain and retries
  opaque if the GLES config rejects alpha compositing.
- On the TV, first verify `libcapi-media-player.so.0` resolves, that passing the ElmSharp
  window handle to `player_set_display(OVERLAY, …)` produces visible video, whether the S90C
  GLES config accepts transparent compositing, and that `player_set_display_roi_area` uses
  the expected pixel coordinates. Then verify start/seek/pause/end/error and audio tracks.
  Text subtitles remain Rune's overlay; image subtitle tracks and AVPlay colour-facts reporting
  are still open.

## Next

1. Visually confirm the Runefin connect screen on the S90C, then exercise Home, detail, library,
   D-pad/Back and 60 fps checks in `docs/design-tizen-native.md` §4.3–4.5.
2. Validate the Phase 2 AVPlay wiring on the S90C and add image-subtitle/track support.
3. Continue the frame-budget work with the breakdown, experiment results and ordered next steps
   in `docs/research/39-tizen-native-frame-profile-2026-12-17.md`.


## Follow-up 2026-12-17: AVPlay compositing, scroll redraws and image cache

- **Visible AVPlay video.** Rune's GLES adapter only advertised `Opaque` composite alpha even
  when the chosen EGL config had an alpha channel, so the Tizen host fell back to an opaque
  surface covering AVPlay's plane. Fork `8b1f57f99` reports `PreMultiplied` when `ALPHA_SIZE > 0`;
  with the shell's `window.Alpha = true` and the in-app ROI reported in physical pixels, AVPlay
  video is visible behind the OSD. AVPlay setup returns `rc=0` for `set_display(DST_ROI)`,
  `prepare_async`, `start`, and `set_display_roi_area` at `0,0 1920x1080`.
- **Full-screen redraw cost.** Detail-page spring scroll frames took 150–350 ms (present blocked
  on GPU work). Rune's GLES backend has no sRGB view-format alias, so opaque images used a
  four-tap linear-decode/re-encode shader path. Fork `fb3445209` adds an opt-in runtime WGSL
  single-tap sRGB image path (`RUNE_GL_SRGB_IMAGE_FAST=1`) without changing checked-in shaders
  or their DXBC/SPIR-V hashes. Fork `0c3940315` adds opt-in hot pinned pipelines
  (`RUNE_GL_HOT_PIPELINES=1`: `ImageFast`, `RectOpaque`, `RectFast` only) to keep fills on the
  specialized pipelines while bounding shader compile time. The Tizen theme also drops box
  shadows, sheen/radial gradients and multi-stop scrim gradients, using flat scrim fills instead
  (`TvPaint::t_scrim`), and only draws placeholder washes during the 120 ms reveal fade. On the
  same three-Down scroll sequence detail-page frames measured ~65–115 ms (down from 150–350 ms),
  static frames ~18–22 ms. There is one ~1 s background-pipeline compile frame on startup; the
  remaining scroll cost is still full-screen fill on the GLES uber shader rather than background
  blur or text shadows.
- **Startup artwork.** Native image workers were validating every cached poster by a full decode
  and then decoding it again for the 27×17 wash: four workers spent ~9 s CPU each at launch.
  Cache hits now use a constant-cost header + JPEG/PNG/GIF end-marker check and read a cached
  `<key>.ph` wash beside the image; only a fresh fetch decodes once to validate and build the
  wash. On the S90C the four workers are idle after the first cached load instead of burning
  ~36 s CPU, and cached artwork no longer waits on that worker burst.
