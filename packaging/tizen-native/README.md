# Tizen native app target and probe

Status: **The native target is implemented on the S90C**: direct first-party EGL/GLES backend
(fork `clean/2026-12-18`, Runefin pin `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1`), P0–P7
frame-budget and visual polish, AVPlay direct playback/scrub, and the native device profile
(409 DirectPlay / 5 Transcode across 414 sampled films). The arm TPK builds, signs, installs and
launches; warm detail D-pad frames measure median 13.73 ms / p95 14.57 ms / max 26.78 ms (P7
runs 13.33–14.55 ms median, 19.76–24.84 ms max), a playing seek is ~234 ms, and steady AVPlay
frames are ~2–4 ms. Remaining gaps: cold launch/first interaction (60–139 ms), first OSD reveal
(~33 ms), surface reattach (~152–207 ms), residual detail first-reveal p95 (16.8–19.6 ms in
some runs), and on-device image-subtitle extraction. See
`docs/design-tizen-native.md` §11 and
`docs/research/41-tizen-native-learnings-2026-12-19.md`.

The original probe was the go/no-go from `docs/design-tizen-native.md`: whether a GPU surface
can render into the Wayland surface behind an ElmSharp window. The `shell/` project became the
Phase 1 .NET host for `crates/runefin-tizen`.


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

- **Blue:** the GPU surface acquired the Evas window's `wl_surface`; Phase 0 passes. The native
  shell can then be installed and tried.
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
- The original wgpu probe needed the `wl_display` as the instance's display handle and a
  `Send + Sync` wrapper. The current app uses the fork's direct EGL/GLES backend
  (`crates/rune-gpu/src/gles`, loaded through `libEGL.so.1`/`libwayland-egl.so.1` and Naga
  GLSL ES 300/310/320) because Tizen 9 has no Mali Vulkan ICD. The backend keeps an `ExecState`
  cache/pooled FBOs/cached views, binds sampled-only mip sub-views directly, lazily
  zero-initializes texture levels, chunks worker uploads, and caches `glProgramBinary` programs.
  Compute and external-texture paths are intentional stubs; AVPlay supplies the video plane.
- Tizen 9's Bifrost EGL has no `EGL_EXT_platform_wayland`; `eglGetDisplay(NULL)` exposes only
  pbuffer configs, while `eglGetDisplay(wl_display)` exposes the 16 window-capable configs.
  The embedded host registers the raw `wl_display` and creates the EGL window surface.
  `runefin_tizen_start` sets `RUNE_GPU_BACKEND=gl` and the Tizen defaults natively because
  .NET's managed `Environment.SetEnvironmentVariable` does not reach native `getenv`.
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
  path uses solid card/bg panels/pills/nav/toast without blur, flat scrims and flat offset text
  shadows. Tizen cards also use inset 2 pt focus edges on the rounded poster (including wide and
  Seerr discover cards), matching rounded placeholders/progress pills and inset cast rings.
  Settings → Reduced motion defaults off only when the viewer has not chosen a setting.
- AVPlay seek calls are asynchronous and reject another seek or pause/start until
  `player_seek_completed_cb`. `crates/runefin-tizen/src/player.rs` serializes one seek at a
  time on the ordered `avplay-controls` worker, coalesces a 70 ms burst latest-wins, and while
  playing pauses before the keyframe seek and resumes after completion; this cut a playing seek
  from ~745–933 ms to ~234 ms and avoids `-26476511` on rapid scrubbing. Position/duration
  cache on that worker every 100 ms; stop wakes and joins it.
- The native device profile advertises Dolby Vision files with an HDR10/SDR/HLG base layer for
  direct play (plain `DOVI` stays transcoded), image subtitles as `External`, up to 1 Gbps,
  VC-1/PCM, MOV/M2TS/MPEG-TS and `mov_text`/VTT. It returned 409 DirectPlay / 5 Transcode over
  414 sampled films; the OSD Why? line surfaces server `TranscodeReasons`. Image subtitle
  extraction on Tizen still needs AVPlay/on-device support.
- ElmSharp reports a 1x1 `Window.Geometry` before the window manager realizes it; fall back
  to `Window.ScreenSize` for the initial surface and pass the computed `scale` on every
  `runefin_tizen_resize`. The embedded host does not receive Rune's native geometry hook, so
  the Tizen ABI must update the runtime scale and art scale itself or images are fetched at
  360 px for 1080p (pixelated backdrops).
- Frame pacing uses the `Ecore` timer delay returned by `runefin_tizen_frame`, not
  `EcoreAnimator`, and idle screens draw no frames. Keep the app's Tizen paint and feature
  branches behind `cfg(feature = "tizen")`; desktop/web effects stay unchanged.

## Profiling and verification

- Build/sign/install: `packaging/tizen-native/build-shell.sh arm`, then `rn-tizen install
  packaging/tizen-native/out/org.runefin.app-arm.tpk --device <tv>:26201 --author ... --distributor ...
  --launch`. Check the launch log for no GL/EGL errors or panics.
- To profile on the TV, create `/home/owner/.cache/runefin-native-profile`; the host and
  backend write `/tmp/runefin-tizen-profile.log`, `/tmp/runefin-gles-profile.log` and the
  removable `/home/owner/.cache/runefin-gles-profile-cache`. **Remove the marker, logs and
  profile cache after profiling** so a normal launch does not keep profiling enabled.
- No TV screen-capture endpoint was available. Visual verification uses the committed core
  snapshots, `scripts/snapshots.sh --all` (156 scenes), Tizen-feature renders across cards,
  shelves, search, playlist edit, detail, Seerr, shortcuts and modal panels, plus the launch/
  error logs and backend/host profile lines.
- App checks: `scripts/check.sh` (guardrails, fmt, clippy, jellyfin-api 55, seerr-api 25,
  runefin 524 / 27 ignored, runefin-tizen 4, release build), `cargo check -p runefin --features
  tizen --all-targets`, wasm check, and `cargo test -p rune-gpu --features gles-tizen --test
  gles_backend` (6/6 on the fork).
