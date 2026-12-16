# Tizen native probe and Phase 1 shell

Status: **probe and Phase 1 shell build for arm; the Phase 1 shell initializes its GPU surface
on the S90C (`surface=0`, `runefin_tizen_start=0`), renders the login and Home screens, and
supports remote/keyboard input. Full frame-pacing checks and AVPlay are still pending.** The probe is the go/no-go from `docs/design-tizen-native.md`: it asks
whether a wgpu surface can render into the Wayland surface behind an ElmSharp window. The
`shell/` project is the Phase 1 .NET host for `crates/runefin-tizen`.

The probe has three parts:

- `native/` — a Tizen shared library that gets the `wl_display` and `wl_surface` behind the
  host's `Evas_Object*` (`evas_object_evas_get` → `ecore_evas_ecore_evas_get` →
  `ecore_evas_wayland2_window_get` → `Ecore_Wl2_Window`). The Tizen 6.0 iot-headed rootstrap has
  the headers but not `libecore_wl2`, so the symbols are resolved with `dlopen` (with a v1 Ecore
  Wayland fallback).
- `wgpu/` — a Rust `cdylib` that creates a wgpu 30 GLES surface from those two pointers, clears
  it once, and exports the error text for the host to display.
- `host/` — a .NET Tizen TV app (ElmSharp) that calls the C probe, then wgpu, and shows a label
  only on failure.

On success the screen is the wgpu clear colour (blue). On failure the label shows the code or the
wgpu error.

## Phase 1 shell

`shell/` is the ElmSharp host that loads the real Runefin app: it calls the C surface probe as
`librunefin_surface.so`, starts `librunefin_tizen.so` (`crates/runefin-tizen`) with the Evas
window's Wayland handles and screen/scale, schedules `runefin_tizen_frame` on an `Ecore` timer
using the delay it returns, maps remote keys to the C ABI key enum, and forwards
resize/pause/resume/terminate. On start failure it shows a label with the C ABI error instead of a
blank screen.

Build the C probe first (`build.sh native arm`), then the shell + Rust cdylib + package:

```sh
TIZEN_HOME=/path/to/tizen-studio DOTNET=/path/to/dotnet \
  packaging/tizen-native/build-shell.sh arm
```

`out/` receives `librunefin_app-<arch>.so` (stripped Rust cdylib) and
`org.runefin.app-<arch>.tpk` with `lib/librunefin_surface.so` and `lib/librunefin_tizen.so`.
The arm build was cross-checked against the Tizen 6.0 rootstrap on the host; the S90C's shell
reports `armv7l`, so `arm` is the first target.

## Toolchain

The Tizen native SDK is not installable on this Arch host; it is used from a disposable Ubuntu
20.04 `bubblewrap` rootfs. The exact setup is in
`docs/research/37-tizen-native-phase0-2026-12-13.md`. It needs:

- Tizen Studio 6.1 with `IOT-Headed-6.0-NativeAppDevelopment-CLI` and
  `NativeToolchain-Gcc-9.2`/`14.2`.
- Rust targets `armv7-unknown-linux-gnueabi` and `aarch64-unknown-linux-gnu`.
- .NET 8 with `Tizen.NET.Sdk/1.2.1` and TizenFX `12.0.0.18510` for the host.

The build is split because the Tizen CLI and cargo/dotnet do not live in the same environment:

```sh
# 1. Where `tizen` is (inside the SDK or its chroot), with the repository visible:
TIZEN_HOME=/home/tizen/tizen-studio \
JAVA_HOME=/home/tizen/tizen-studio/jdk \
PATH=/home/tizen/tizen-studio/jdk/bin:/home/tizen/tizen-studio/tools/ide/bin:$PATH \
  packaging/tizen-native/build.sh native arm

# 2. On the host, pointing at the same extracted SDK root:
TIZEN_HOME=/path/to/tizen-studio \
DOTNET=/path/to/dotnet \
  packaging/tizen-native/build.sh app arm
```

Repeat with `aarch64` for a 64-bit TV. `out/` receives
`librunefin_tizen-<arch>.so`, `libwgpu_probe-<arch>.so` and the final
`org.runefin.probe-<arch>.tpk`.

## Install

Read the TV's architecture from the `capability:` sdb service (the react-native-tizen CLI's
`readCapabilities` is the ready-made client), then sign and install the matching tpk:

Probe:

```sh
rn-tizen install packaging/tizen-native/out/org.runefin.probe-arm.tpk \
  --device <tv>:26201 --author <author.p12> --distributor <distributor.p12> --launch
```

Phase 1 shell:

```sh
rn-tizen install packaging/tizen-native/out/org.runefin.app-arm.tpk \
  --device <tv>:26201 --author <author.p12> --distributor <distributor.p12> --launch
```

`rn-tizen install` re-signs the package; the `.tpk` from `dotnet build` is signed with a default
certificate that no retail TV accepts. The Samsung distributor certificate must list the TV's
DUID.

## What the probe tells us

- **Blue:** wgpu acquired the Evas window's `wl_surface`; Phase 0 passes. The Phase 1 shell can
  then be installed and tried.
- **A label with a code:** the C probe could not find the Ecore Wayland ABI, or wgpu refused the
  surface; the label names the failure. The note lists the fallbacks (ELM `GLView`, a
  `wl_subsurface`, an alpha window with a transparent Evas canvas).
- **Black with no label:** wgpu rendered, but the Evas canvas overwrote the buffer; that is a
  compositing problem, not a wgpu problem.

## Gotchas

- The Tizen Studio CLI installer's GUI phase ended after `Initializing finished`; its
  `tizen-sdk.zip` was unzipped by hand and `sdk.info` written with the install, data and JDK paths.
- The `SharedLibrary` template creator throws an NPE after writing the source and
  `project_def.prop`; `tizen build-native` still works.
- `Ecore_Wl2.h` includes `<wayland-client.h>`, which the rootstrap does not ship; the C probe
  declares the four `ecore_wl2_*` symbols itself.
- wgpu 30's GLES/Wayland path needs the `wl_display` as the instance's display handle, and the
  wrapper must be `Send + Sync`. `get_current_texture` returns a `CurrentSurfaceTexture` enum;
  present with `queue.present(frame)`.
- Tizen 9's Bifrost EGL has no `EGL_EXT_platform_wayland`; `eglGetDisplay(NULL)` exposes only
  pbuffer configs, while `eglGetDisplay(wl_display)` exposes the 16 window-capable configs.
  Rune's embedded Linux path registers the `wl_display` and `wgpu-hal` uses it as the EGL
  display. `runefin_tizen_start` sets `RUNE_GPU_BACKEND=gl` natively because .NET's managed
  `Environment.SetEnvironmentVariable` does not reach native `getenv`.
- The shell's error `Label` must set `SlideMode = LabelSlideMode.None` and a wrap type; the
  default slides long text and only shows a fragment at a time.
- Do not drive frames with `EcoreAnimator`: a frame takes ~20 ms in GLES present, so the
  animator's 1/60 s tick stays overdue and keeps Ecore from polling Evas input events (keys
  arrive ~20 s late). `runefin_tizen_frame` now returns the next-check delay and the shell
  reschedules an `EcoreMainloop.AddTimer`; an idle screen does not present frames, while
  input/resize schedule an immediate tick. Call `window.PullUp()` and `window.Active()` on
  show/resume for keyboard focus.
- Keep Rune's `jpeg` feature enabled in `crates/runefin/Cargo.toml`: without it Jellyfin's
  JPEG posters fail to decode and the cards show only the 27×17 placeholder, which looks
  extremely pixelated. `image::tests::rune_decodes_a_fetched_jpeg` guards this.
- Phase 2 AVPlay wiring lives in `crates/runefin-tizen/src/player.rs`; it `dlopen`s
  `libcapi-media-player` so the UI still starts if the TV lacks the library. The shell passes
  `window.Handle` via `runefin_tizen_set_player_window`, sets `window.Alpha = true`, and Rune
  requests a transparent surface with an opaque fallback. The in-app view reports the video
  rect and sets AVPlay to `DST_ROI`; first TV checks must confirm the display handle, alpha
  compositing and ROI coordinate scale.
- Backdrop blur and blurred text-shadow layers are very expensive on the S90C GLES stack
  (~80–90 ms for the detail Back pill's `backdrop_blur`, ~24 ms for readable-text blur during
  animations). The Tizen host enables Rune's Reduce Transparency mode, and the `tizen` theme
  path uses stronger translucent fills and flat offset text shadows instead of blur layers.
  Settings → Reduced motion is wired to Rune and can be used to test instant transitions.
- ElmSharp reports a 1x1 `Window.Geometry` before the window manager realizes it; fall back
  to `Window.ScreenSize` for the initial surface and pass the computed `scale` on every
  `runefin_tizen_resize`. The embedded host does not receive Rune's native geometry hook, so
  the Tizen ABI must update the runtime scale and art scale itself or images are fetched at
  360 px for 1080p (pixelated backdrops).
