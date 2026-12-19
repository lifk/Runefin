# Runefin on Tizen TV — native target design

Status: **Direct first-party EGL/GLES backend, P0–P7 and AVPlay scrub work are landed
(fork `clean/2026-12-18`, Runefin pin `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1`).** The S90C
installs, launches, renders, accepts D-pad input, direct-plays Dolby Vision base layers through
AVPlay and shows the OSD behind the transparent video hole with no GL/EGL errors or panics. The
warm fixed D-pad sequence measures median 13.73 ms / p95 14.57 ms / max 26.78 ms on the final pin
(P7 polish runs: median 13.33–14.55 ms per key frame, max 19.76–24.84 ms) with one pass and zero
temporary FBOs/textures/copies/uploads; steady AVPlay frames are ~2–4 ms and a playing seek is
~234 ms after seek coalescing and pause/resume. The native profile direct-plays 409 of 414
sampled films (the five remaining are explained below). P7 visual detail polish is landed; cold
launch/first interaction (60–139 ms), first OSD reveal (~33 ms), surface reattach
(~152–207 ms) and residual detail first-reveal paint frames (16.8–19.6 ms p95 in some runs)
remain open for the next pass. See
`docs/plans/2026-12-18-gles-backend-optimization.md` for measurements and
`docs/research/41-tizen-native-learnings-2026-12-19.md` for the consolidated lessons. The target
S90C reports `armv7l`, so the 32-bit `arm` probe and build come first. Nothing here changes the
shipping web or desktop targets.

Date: 2026-12-10
Target: Samsung Tizen 9.0 TVs from 2021 on; first device `TQ77S93CATXXC` (S90C 77").
Related: `docs/design.md` (the app contract), `docs/engineering.md` §8 (web build),
`docs/research/36-tizen-9-packaging-2026-12-08.md` §7a–7c (the evidence), `AGENTS.md`.

## 1. Why

The Tizen web app works, but it has three ceilings that tuning cannot remove:

- **No JSPI on Tizen 9's Chromium 120.** Every Jellyfin call outside Rune task work is a
  synchronous XHR. Measured on the TV: 0.5–1.1 s frozen frames during the first Home load,
  and the same with images blocked. The renderer itself is fine (p95 16.8 ms at rest, one
  67 ms frame in 777 during D-pad input).
- **HEVC cannot be presented by the browser.** Direct play of the 4K HEVC/HDR file decodes
  but `drawImage` and `texImage2D` read pure black and `requestVideoFrameCallback` never
  fires. The film must be transcoded, and Jellyfin's first progressive MP4 fragment takes
  10–35 s (a 4K HDR transcode on the server, with a 1 GB probe over the network mount).
- **The browser owns the process.** Even with a prefetch that makes the normal Play path
  start in 1–2 s, a cold play and every first load still pay the browser's costs.

The spike answered the important question: a **.NET TV app** (the store-accepted category)
can draw with ElmSharp and create a real EFL `GLView`, and the same store model lets a
.NET app bring a native library (react-native-tizen already ships that way). That is the
host shape a native Rune target needs. The browser stays the fallback for older TVs and
for desktop.

## 2. Goals and non-goals

Goals:

- A native Tizen app on 2021+ TVs: instant launch, no browser, no synchronous XHR, native
  threads, AVPlay for 4K HEVC/HDR.
- Reuse the Runefin app: `screens/`, `state/`, `theme.rs`, the Jellyfin API and the
  existing UI; only the platform shell and the player are new.
- Keep the web target and the desktop targets working from the same tree.
- A build and signing path that does not require Tizen Studio for the app shell.

Non-goals:

- Replacing the web target or the desktop app.
- A new renderer, a second text stack, or a web view.
- Supporting pre-2021 TVs natively (they block bundled native libraries; they keep the web
  app or are out of scope).
- A store submission in this project; the package shape is prepared, publishing is separate.

## 3. What the spike already validated

On the S90C, Tizen 9.0:

- A .NET app built with `Tizen.NET.Sdk/1.2.1`, `TargetFramework=tizen80`,
  `TizenNetPackageVersion=12.0.0.18510`, `dotnet build -c Release`, manifest
  `<profile name="tv"/>` + `<ui-application type="dotnet" ...>`, installs and is listed by
  the TV registry as `dotnet` / `uiapp`.
- The Samsung Partner certificate signs it. The Apps2Samsung `.p12` files use
  indefinite-length ASN.1 and must be normalized with OpenSSL before the `rn-tizen` signer
  accepts them.
- ElmSharp `Window` + `Label` draws on the TV.
- A real EFL `GLView` is created through P/Invoke: `elm_glview_add(window.Handle)`,
  `elm_glview_init/resize/render_func_set`, then **`elm_win_resize_object_add`**. The
  `elm_glview_resize_object_add` name does not exist on this TV.
- `rn-tizen install <tpk> --author ... --distributor ... --device <tv:port> --launch`
  signs, installs and launches over the TV's sdb in a few seconds.

Later phases validated the Rust `cdylib` on the TV, direct GLES/EGL host, AVPlay compositing
and frame timing; see section 11 (Direct GLES migration verification, 2026-12-18) and
`docs/research/37-tizen-native-phase0-2026-12-13.md`. The react-native-tizen runtime proves the
`.so` boundary on the same TV generation; the spike proves the host and the GL surface.

## 4. Architecture

One process, two layers, plus the TV's video plane:

```
Tizen app (dotnet, profile tv)
┌───────────────────────────────────────────────────────────────────┐
│ .NET shell (C#, ElmSharp)                                         │
│  · Elm window (alpha), ELM GLView, Ecore animator (60 Hz)         │
│  · Window.KeyDown / lifecycle -> C ABI                            │
│  · AVPlay display rect / window hole for the video                │
│                                                                   │
│  librunefin_tizen.so (Rust, cdylib)                               │
│   · Rune embedded host (direct GLES/EGL -> Wayland wl_surface)          │
│   · runefin: screens, state, Latest workers, API, theme           │
│   · player_tizen: AVPlay (open, prepare, play, seek, tracks)      │
└───────────────────────────────────────────────────────────────────┘
          AVPlay video plane (below the window, through the hole)
```

No browser, no web view, no async runtime. The shell is the store-visible app; the Rust
library is the real client.

### 4.1 The .NET shell

- Creates one full-screen ElmSharp `Window` with `Alpha = true` so the AVPlay plane can
  show through the video rect.
- Calls the C surface probe (`packaging/tizen-native/native/src/runefin_tizen.c`) with the
  ElmSharp window handle to obtain its Wayland `wl_display`/`wl_surface`, then passes those
  and `RunefinTizenConfig` to `runefin_tizen_start`. The library creates the direct EGL/GLES
  Wayland surface from those raw handles and owns all drawing; the `GLView` path stays a
  fallback if Evas overwrites the surface.
- Schedules an `Ecore` timer with the delay returned by `runefin_tizen_frame` and calls it
  again when due. The library presents only for input, animation, a timer deadline or a
  worker wake, so a static screen does not redraw every display tick.
- Forwards `KeyDown`/`KeyUp` (D-pad, Back, media, colour keys) and pointer events to the
  C ABI. The app's key handling stays in `crates/runefin` (`on_key`, `tv_focus`).
- Forwards `OnPause`, `OnResume`, `OnTerminate` and window resize.
- Sets the AVPlay display rectangle and the transparent hole from the rect the library
  reports; it never draws app UI itself.
- The shell contains no product logic and no network code.

### 4.2 C ABI

`crates/runefin-tizen` exports the C ABI in `include/runefin_tizen.h`:

```c
typedef struct {
    uint32_t width;      /* physical pixels */
    uint32_t height;
    float scale;         /* logical viewport = width/scale by height/scale */
    int32_t big_screen;  /* non-zero for the 10-foot layout */
} RunefinTizenConfig;

int  runefin_tizen_start(void *display, void *window, const RunefinTizenConfig *config);
int  runefin_tizen_frame(void);
void runefin_tizen_resize(int width, int height, float scale);
void runefin_tizen_key(int code, int pressed, int repeat);
void runefin_tizen_pointer(int x, int y, int action);
void runefin_tizen_set_player_window(void *window);
void runefin_tizen_video_rect(int x, int y, int width, int height, int visible);
void runefin_tizen_pause(void);
void runefin_tizen_resume(void);
void runefin_tizen_stop(void);
const char *runefin_tizen_last_error(void);
```

`display`/`window` are the Evas window's `wl_display`/`wl_surface` from the surface probe.
Key codes use the stable `RUNEFIN_TIZEN_KEY_*` enum in the header (D-pad, OK, Back, media,
Menu, Info, Exit, channel up/down); pointer actions are move/down/up. `runefin_tizen_start`
returns zero when the GPU and first surface are ready, non-zero with a message through
`runefin_tizen_last_error` otherwise. All functions are main-thread only; the shell calls
them from EFL callbacks. The Rust side keeps the app state in a main-thread `RefCell` and
never blocks it: network work stays in `Latest` task workers on native threads.

### 4.3 Rune embedded host

Rune already has the right base: `crates/rune/src/platform/embed.rs` hosts a renderer in a
window the host owns, and its desktop raw-window-handle path accepts a matched Wayland
display/window pair. The Tizen target uses that existing path rather than a new Rune
`target_os` arm:

- **Surface.** The C probe turns the ElmSharp window into `wl_display`/`wl_surface`:
  `evas_object_evas_get(win)` → `ecore_evas_ecore_evas_get(evas)` →
  `ecore_evas_wayland2_window_get` → `ecore_wl2_window_display_get`/`ecore_wl2_display_get`
  and `ecore_wl2_window_surface_get`. (`ecore_evas_object_ecore_evas_get` only handles
  `ecore_evas_object_image_new` canvases and returns NULL for an ElmSharp window.) The library
  registers the `wl_display` with Rune and `LayerHost::from_window_handle_app` creates the
  direct EGL/GLES Wayland surface from those handles.
- **GPU.** Direct first-party GLES/EGL backend (`crates/rune-gpu/src/gles`, `rune-gpu/gles-tizen`,
  exposed as `rune/gles`) on the Mali-G51; no Vulkan assumption. Tizen 9 lacks
  `EGL_EXT_platform_wayland`, and `EGL_DEFAULT_DISPLAY` exposes only 28 pbuffer configs (no
  `EGL_WINDOW_BIT`); the window-capable display is the one returned by
  `eglGetDisplay(wl_display)`, so the embedded Rune host registers the raw display handle and the
  backend selects window configs on that display (`wl_egl_window` + EGL window surface,
  transparent alpha when advertised, GLES 3.0+). `runefin_tizen_start` selects
  `RUNE_GPU_BACKEND=gl` with native `std::env::set_var` (a .NET
  `Environment.SetEnvironmentVariable` does not update the native environment); the `tizen`
  Cargo feature links `rune/gles`.
- **Backend shape (2026-12-18).** The backend loads `libEGL.so.1` and `libwayland-egl.so.1` at
  runtime (`khronos-egl` dynamic + `glow`), translates WGSL to GLSL ES 300/310/320 with Naga
  (`ADJUST_COORDINATE_SPACE`) and remaps uniform/sampler bindings after link, and executes
  command buffers synchronously under a per-device GL lock. The optimized pass adds a persistent
  `ExecState` GL cache, pooled FBOs and cached view aliases, same-format mip sub-views of
  sampled-only textures bound directly through cached `TEXTURE_BASE_LEVEL`/`TEXTURE_MAX_LEVEL`
  (format reinterpretation and render-attachment partial views copy an alias), lazy per-level
  texture zero-init, chunked
  worker uploads with off-UI-thread throttling, Naga module reuse and a disk
  `glProgramBinary` program cache, env-gated per-frame backend counters
  (`RUNE_GLES_PROFILE`) and embedded frame phase counters. The swapchain still renders to an
  internal texture/FBO and blits with reversed Y into the EGL window at present; direct-to-window
  rendering was rejected because of orientation, sRGB/blend-target and transparent AVPlay plane
  handling. Compute pipelines and external textures are intentionally unimplemented: the Tizen
  app uses AVPlay's video plane behind a transparent hole. The fork GL fast paths
  (`RUNE_GL_SRGB_IMAGE_FAST`, `RUNE_GL_HOT_PIPELINES`) and Tizen paint/layout policy are
  described in `docs/plans/2026-12-18-gles-backend-optimization.md`.
- **Fork pin (2026-12-18).** Upstream retired the vendored wgpu/wgpu-hal/naga stack and moved to
  direct Metal/DX12/Vulkan/WebGPU backends. The fork merges upstream `fe288ae75d` as
  `3b2486b347` on `clean/2026-12-18` and adds this direct GLES backend plus the P0-P6
  optimization commits (including `6007bf66d9` so downstream `rune/test-support` forwards
  `rune-runtime/test-helpers`). Runefin pins `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1`, drops the old
  `[patch.crates-io]` wgpu/wgpu-hal/naga entries, and enables the upstream gates on its Rune
  dependency (`uber-shaders`, `layer-effects`, `partial-damage`, `retained-paint`,
  `desktop-shell`, `animated`, `svg-raster`, `text-edit`, `virtual-list`, plus
  `rune/gles` on Tizen). See
  `docs/research/40-rune-upgrade-and-divergence-2026-12-17.md`.
- **Frames.** `LayerHost::frame()` renders into the surface and reports whether it drew,
  whether animation continues, and the next wake deadline. `runefin_tizen_frame` gates the
  call on input/dirty state, `animating`, the wake deadline, a worker-wake flag and the
  100 ms active-playback poll, and returns the milliseconds until the next check (0 for
  animation, a timer deadline, or a 50 ms idle poll). The shell reschedules an `Ecore` timer
  with that delay; an idle screen consumes no GPU frames and input/resize replace the timer
  with an immediate one. `EcoreAnimator` is not used (its overdue 1/60 s tick starved Ecore's
  fd poll and delayed Evas key events by ~20 s while a present waited); the host instead
  paces consecutive animation frames 16.667 ms apart with the timer so the S90C's deferred
  EGL buffer wait sits between frames, while input wakes preempt it. Key releases mark dirty
  only when `key_up` changed state. `window.PullUp()` and `window.Active()` are called on
  show and resume so the window owns keyboard focus.
- **Effects and motion.** The S90C GLES stack makes backdrop blur and offscreen text-blur
  layers disproportionately expensive: profiling the movie detail page measured ~90 ms for the
  Back pill's `backdrop_blur(12)` alone and ~24 ms for per-label `.blur(2.0)` shadows on
  animated redraws. The Tizen host always enables Rune's Reduce Transparency (dropping backdrop
  blur passes at paint time), the `tizen` feature skips those blur layers, uses the solid
  `card`/`bg` surface for frosted panels, pills, the nav rail and the toast so the page cannot
  read through without a blur, routes scrims to flat translucent fills, and gives
  `readable_text` a flat offset copy without a wrapper layer. Tizen cards drop the
  `clip_rounded` wrapper, decorative hover/sheen layers and motion/animated tracks, draw the
  rounded poster through the image shader (rounded fallback placeholders and an inset 3 pt
  progress pill match it), and single-line truncate titles; focus is a fully inset edge on the
  rounded poster — for vertical cards, wide cards and Seerr discover cards — so rail viewports
  and rounded corners never cut it, and the root focus glow/focus scale is skipped. Cast
  portraits are capped at 10 and memoized with an inset focus ring, and Similar at 8; playlist
  edit badges leave the top-right Remove control clear. Wide-card title/meta on image chrome
  stay white in both themes because the scrim is always dark. The host defaults Reduced motion on only when the viewer has
  not chosen a setting (`state.config.reduce_motion.is_none()`); Settings → Reduced motion
  persists an explicit On/Off choice and `Cx::reduced_motion` lands springs immediately.
- **Input.** The shell maps remote keys to the stable `RUNEFIN_TIZEN_KEY_*` constants; the
  library translates them to `rune::KeyEvent` and feeds the app's `on_key`/runtime exactly as
  the web and desktop entries do. Pointer actions are translated the same way. While an
  in-app player is active but its OSD is hidden, direction keys fall through to the player
  handler rather than being swallowed by the route underneath, revealing the OSD and
  scrubbing/seeking immediately.
- **Lifecycle.** Pause detaches the surface; resume reattaches it to the stored Wayland
  handles and marks dirty. The app's `poll` keeps its state; no work on the UI thread. On the
  S90C foregrounding another app stopped Runefin frames and relaunching it resumed drawing
  with AVPlay still active; the first surface-reattach frame can still pay a one-off present
  wait.
- **Entry and scale.** `crates/runefin-tizen` is the cdylib owning the pointer/FFI seam and
  `LayerHost`; `runefin::tizen::app(big_screen, scale)` builds the same `AppSpec`
  (init/setup/poll/on_key/view) for it. The embedded host does not run Rune's native
  `on_window_geometry` hook, so the Tizen ABI applies the host scale (1080p / 720 = 1.5) to
  the runtime and the app's art scale at start and on resize. The shell falls back to
  `Window.ScreenSize` when ElmSharp reports the pre-realize 1x1 geometry, so the first
  surface is 1920x1080 rather than starting at 1x1.
- **Target identity.** Tizen's Rust targets are standard Linux targets, not
  `target_os = "tizen"`: the S90C reports `armv7l`, so the first target is
  `armv7-unknown-linux-gnueabi`. Runefin therefore selects platforms with Cargo features:
  `desktop` is the default native feature; `tizen` is the embedded build (no GStreamer, D-Bus,
  gamepad, idle inhibitor or desktop window loop). Shared web-style platform stubs keep the
  player, handoff, media, MPRIS, pad and audio-probe seams compiling until AVPlay and the
  Tizen services replace them. `runefin` keeps `unsafe_code = "forbid"`; the unsafe FFI and
  raw-handle code stays in `crates/runefin-tizen`.

The app's screens, state and theme are shared, with small `cfg!(feature = "tizen")`
paint/layout branches for TV effects, cards and cast. Storage/history/checkpoint/home-cache
native paths use standard Rust filesystem code on Tizen for now.

### 4.4 Video and compositing

AVPlay is the reason the port is worth doing: it decodes 4K HEVC/HDR on the TV's hardware
and starts in under a second, with no server transcode.

- `player_tizen` implements the existing `Player` API through a safe `TizenPlayer` trait;
  `crates/runefin-tizen/src/player.rs` supplies the AVPlay backend. It loads
  `libcapi-media-player` at run time with `dlopen` (so a missing library reports a player
  error instead of preventing the UI from loading), creates and prepares the player on the UI
  thread, wires completed/error/buffering callbacks, and covers open/prepare, play/pause,
  seek, rate, volume/mute, position, duration, buffering, audio-track selection and stop.
  Main-thread display setup is queued to the frame timer from the network worker that starts
  playback. AVPlay controls (pause/play, seek, rate, volume/mute, audio-track select) run on
  one ordered `avplay-controls` worker; position and duration are cached atomically and
  refreshed on that worker every 100 ms, with a stop message waking teardown so no AVPlay call
  blocks the UI frame. Seeks are different from the other controls: `set_play_position` is
  asynchronous and rejects another seek (or pause/start) before `player_seek_completed_cb`,
  so the worker serializes one seek at a time and keeps only the newest target from a 70 ms
  burst window (consecutive seeks coalesce latest-wins; non-seek controls stay in order). While
  playing, the worker pauses before the keyframe seek and resumes after completion; that cut
  the S90C's seek completion wait, and avoids AVPlay error `-26476511` on rapid scrubbing.
- The video is a TV plane **below** the app window. The shell sets `Window.Alpha = true` and
  gives the player the ElmSharp window handle. The `tizen` in-app view skips the Rune video
  surface and full-screen black fill, reports its laid-out video rect in logical points, and
  the library sets AVPlay's display mode to `DST_ROI` with that rect in physical pixels. A
  transparent Rune swapchain is requested first with an opaque fallback if the GLES config has
  no alpha compositing mode. On the S90C the EGL config initially reported only `Opaque`; Rune
  fork `8b1f57f99` exposes `PreMultiplied` when the selected config carries an alpha channel, and
  the video plane is now visible behind the OSD at the reported ROI.
- Text subtitles stay Rune's overlay (as web); image subtitles (PGS/VobSub) are declared
  `External` in the shared native device profile so the server does not burn them in and force
  a transcode. On desktop they are extracted with ffmpeg and decoded in-process; on Tizen they
  still need AVPlay/on-device extraction support (otherwise the track fails with the existing
  explanation).
- Playback reporting is unchanged: the app still sends start/progress/stopped with the final
  position; the position comes from AVPlay.
- The OSD, next-up card and all panels stay Rune, drawn over the video plane.

### 4.5 Frame loop and performance

- 60 Hz target, 16.7 ms budget. The Tizen frame gate presents only for input, animation,
  timers or worker wakes; an idle screen draws nothing and parks the main loop on its timer
  and fd poll.
- No synchronous I/O on the UI thread. `Latest` runs on native threads; the API calls are
  ordinary blocking Rust on those threads, so the web transport problem disappears.
- First frame target: **< 1.5 s** on the S90C (the web app's wasm compile alone was ~2.2 s;
  KROMA measured 1.2 s for their native shell against 2.1 s web on a 2024 The Frame).
- Video start target: **< 1 s** for a 4K HEVC/HDR file, direct via AVPlay.
- D-pad: no frame over 32 ms; 60 fps at rest.

Measured on the S90C (1920x1080, 60 Hz surface, TV GLES, official arm TPK with fork `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1`).

- **Tizen defaults and paint budget.** `runefin_tizen_start` selects the GLES backend and sets
  `RUNE_GL_SRGB_IMAGE_FAST=1`, `RUNE_GL_HOT_PIPELINES=1`, `RUNE_SCROLL_PIXEL_SNAP=1`,
  `RUNE_WHOLE_FRAMES=1`, `RUNE_PAINT_TEXT_FILL_BUDGET_US=1500` and
  `RUNE_TEXT_PREFETCH_VIEWPORTS=8.0`; the host keeps Reduce Transparency on and defaults
  Reduced motion only when the viewer has no explicit setting. `theme::TvPaint` routes box
  shadows, chip sheens and radial glows to no-ops on `tizen`, replaces scrim gradients with
  flat translucent fills (`t_scrim`, including `t_soft_scrim`), and uses a flat offset text
  shadow without the wrapper layer. Tizen cards, cast and Similar rails use the simplified
  paint/caps and inset focus edges described in §4.3.
- **Native playback profile (2026-12-18).** `Client::device_profile()` now advertises
  Dolby Vision files with an HDR10/SDR/HLG base layer for direct play (only plain `DOVI`
  without a compatible base layer stays transcoded), declares image subtitle formats
  `External`, raises the LAN bitrate cap to 1 Gbps, and adds VC-1, PCM, MOV/M2TS/MPEG-TS
  containers and `mov_text`/VTT subtitles. On the home server's 414-movie PlaybackInfo check
  the first 200 moved from 134 DirectPlay / 66 Transcode to 198 / 2; across all 414 the new
  profile gives **409 DirectPlay / 5 Transcode**. The remaining five are plain `DOVI` profile 5
  (three, expected), one item with no media metadata, and one Blu-ray folder rip. Verified on
  the S90C:
  a Dolby Vision MKV (`DOVIWithHDR10`) and MP4 (`DOVIWithHDR10Plus`) both played as
  `DirectPlay` with advancing position and no error log. The OSD Why line now surfaces the
  server's `TranscodeReasons` when present.
- **GLES backend fast paths.** State/attrib/uniform caching, pooled FBOs and cached view
  aliases; same-format mip sub-views of sampled-only textures bind directly with cached
  base/max levels (format reinterpret and render-attachment partial views copy an alias); lazy
  texture-level zero-init;
  chunked yielding worker uploads; Naga module reuse plus a disk `glProgramBinary` cache; the
  GLES single-tap opaque sRGB `ImageFast` branch; and embedded frame phase/stage profiling.
  Decoded cached artwork starts its off-UI-thread upload through `Pixels::warm()`; cached Home
  artwork requests are deferred when startup opens a saved non-Home screen, and Home load
  completions refresh only the current route's images.
- **S90C fixed D-pad sequence.** On the final TPK, the sequence `Up x4, Down x4, Right x3,
  Left, Down, Right, Left` measured over its 14 steady key frames after the first settling key:
  **wall median 13.73 ms, p95 14.57 ms, max 26.78 ms** (last 14: median 13.87 ms, p95 14.57,
  max 26.78; an earlier run measured median 11.65 ms, p95 15.35 ms, max 18.44 ms). Each key
  frame is **1 pass, 21-39 draws across the detail sections, 13-15/38 programs, 0 temporary
  FBOs/textures/copies/uploads, compiles=0**; backend exec ~1-3 ms, blit 0.19-0.38 ms, swap
  0.19-1.4 ms, present CPU 0.23-0.40 ms, lock wait <=0.05 ms. Host phases: runtime ~7-14 ms,
  prepare ~0.1 ms, render ~1-4 ms, submit ~2-4 ms.
- **AVPlay UI.** Steady playback poll frames run ~2-4 ms wall, Left/Right seek ~2.4 ms, and
  warm pause/resume/OSD frames <=~7.4 ms; AVPlay calls are queued off the UI thread and its
  clock is cached. A playing seek dropped from ~745–933 ms to ~234 ms once seeks coalesce on the
  70 ms latest-wins window and pause/resume around the keyframe seek (see §4.4 and §11). Playback
  start, suspend/resume and first-time OSD reveal can still have one-off present/layout spikes
  (observed ~33 ms first OSD reveal in an earlier cold run and ~152–207 ms surface reattach first
  frame); the initial cold launch/first interaction also still has 60–139 ms frames while
  network/artwork warm.
- **P7 visual detail polish (2026-12-18).** TV cards draw a fully inset 2 pt focus edge on the
  rounded poster itself (vertical cards, Home wide cards and Seerr discover cards), missing-art
  placeholders match the 10 pt image radius, card progress is an inset rounded 3 pt track/pill,
  playlist edit badges leave the Remove control clear, selected checks use `on_accent`, cast
  rings are inset, and wide-card title/meta stay white on image chrome in both themes. Tizen
  frosted panels, pills, the nav rail and toast use the solid card/bg surface without blur.
  Repeated fixed D-pad runs measured median 13.33–14.55 ms per key frame (max 19.76–24.84 ms),
  1 pass, 30–39 draws, zero temporary FBOs/textures/copies/uploads and `compiles=0`; the
  residual first-reveal p95 frame is 16.8–19.6 ms in some runs, still under the 32 ms max gate.
- **Artwork cache.** Native image workers now validate a cached file by header plus JPEG/PNG/GIF
  end marker and read the cached `<key>.ph` wash instead of decoding full artwork twice every
  launch; only a fetch decodes once into the wash. On the TV the four image workers went from
  ~9 s CPU each during startup to idle after the cache hit, and images appear without waiting on
  the worker burst.


## 5. Build, sign, install

The spike's recipe is the base; see `docs/research/36` §7c for the exact commands.

Shell:

```sh
# .NET 8 SDK + Tizen.NET.Sdk; no Tizen Studio
dotnet build -c Release          # bin/Release/tizen80/<id>-<version>.tpk
```

Manifest:

```xml
<manifest package="org.runefin.app" version="0.5.1" api-version="6.0"
          xmlns="http://tizen.org/ns/packages">
  <profile name="tv" />
  <ui-application appid="org.runefin.app" exec="Runefin.dll"
                  type="dotnet" launch_mode="single" hw-acceleration="on" ...>
    ...
  </ui-application>
</manifest>
```

Rust:

```sh
# S90C reports armv7l; aarch64 is the second architecture for newer TVs.
cargo build --release --target armv7-unknown-linux-gnueabi \
  -p runefin-tizen
# Tizen 6.0 rootstrap sysroot/GCC; cdylib links only the runtime libs it uses
```

Copy `librunefin_tizen.so` and the C surface probe `librunefin_surface.so` into the `.tpk`'s
`lib/` (the Tizen loader finds them; the shell's `DllImport` names resolve to those files).
`packaging/tizen-native/build-shell.sh` performs the cross build, strips the Rust library,
builds the .NET shell and packages `out/org.runefin.app-<arch>.tpk`. `cargo test -p
runefin-tizen` exercises the key map, argument validation and unstarted no-op contract on the
host. The armv7 TPK installs and launches on the S90C via `rn-tizen install`; on the TV the
C surface probe returns 0, `runefin_tizen_start` returns 0, and the shell's animator keeps
calling `frame()`. The S90C renders the login and Home screens, the on-screen keyboard
supports D-pad row/lane navigation, and `runefin_tizen_frame` returns a next-check delay so
idle screens sleep instead of redrawing. The armv7 TPK now also direct-plays Dolby Vision
base layers and plays/seeks/OSD/suspend-resumes through AVPlay on the S90C; see §11 and
`docs/research/41-tizen-native-learnings-2026-12-19.md` for the verified state and remaining
spikes.

Signing:

- Use the Samsung Partner certificate whose `device-profile.xml` lists the TV's DUID.
- The Apps2Samsung `.p12` files are indefinite-length ASN.1; normalize with
  `openssl pkcs12 -nodes` + `openssl pkcs12 -export` before the signer.
- For development, `rn-tizen install` signs/installs over sdb; for releases, a small script
  or the Tizen CLI with a profile. `rn-tizen` is a development tool, not a runtime
  dependency.

Process rules (from `AGENTS.md`):

- A Tizen target in Rune is a **Rune fork change**: bump the pin as a standalone commit,
  run `scripts/upstream-sync.sh`, `scripts/check.sh` and `scripts/snapshots.sh`, and include
  the core-view diffs if the app UI changed.
- No `unwrap`/`todo!` outside tests; no blocking work in `poll`; every interactive element
  keeps its key and accessible name.
- New build/runtime dependencies are listed in §10 of this document; if the target is
  accepted, add the dependency line to `docs/design.md` as well.

## 6. Phases

| Phase | Work | Exit criterion |
| --- | --- | --- |
| **0. Surface (2–3 days)** | Rust `cdylib` + direct GLES/EGL creates/clears the Wayland surface; loaded by the .NET shell. | A visible colour on the TV, `frame()` at 60 Hz, no crash. If this fails, stop. |
| **1. Host (1–2 weeks)** | Tizen arm in Rune's embedded host; C ABI; input/lifecycle; the existing app runs on the TV. | Home, detail and library screens; D-pad and Back; 60 fps; no frame over 32 ms. |
| **2. Video (2–4 weeks)** | `player_tizen` over AVPlay; OSD; audio/subtitle tracks; seek; reporting; video hole. | A 4K HDR film starts < 1 s, plays HDR with audio, seeks, stops, and reports progress. |
| **3. Package (1–2 weeks)** | Shell + Rust `.tpk`; signing; CI cross build; suspend/resume; cold start. | Clean install on the TV; cold launch < 1.5 s; suspend/resume; no crashes. |
| **4. Polish** | Perf, focus, edge cases, store package. | The TV experience is at least as good as the web app on every screen it kept. |

The web app stays the fallback throughout. If Phase 0 fails, the web app is the Tizen answer
and this document is closed.

## 7. Risks

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Direct GLES cannot use the `wl_surface`/EGL display | Blocks the port | Phase 0; validate window configs on `eglGetDisplay(wl_display)`, raw GLES/`glow` surface |
| Rune's embedded host is Apple/Android-gated | Medium | Use the existing raw-Wayland `LayerHost` path behind the `tizen` feature; no new Rune arm needed |
| AVPlay plane/hole compositing is wrong | Video invisible or covers the OSD | Follow RN's `VideoHoles`; test with a local video before the server |
| Tizen 6.0 cross toolchain on this host | Build friction | Ubuntu container or the rootstrap packages; document the exact toolchain |
| Rune rev bump churn | Process cost | One standalone bump per phase; the app pin stays on a tested commit |
| Mali-G51 at 60 fps with the direct GLES backend | Medium | Re-measure after the migration; the renderer already held 60 fps on the same GPU |
| Store acceptance of a .NET shell with a native lib | Low | The category is accepted; native libs are allowed on 2021+ TVs |
| Pre-2021 TVs | Scope | Web fallback; no native package |
| Signing/certificate rotation | Release friction | Keep the profile/DUID process documented; a CI signing step |

## 8. Testing

- **Host/unit, no TV:** the C ABI contract (start/frame/stop, resize, lifecycle), the key
  map, frame-damage skipping, the player state machine with a mocked AVPlay, the video rect
  and hole reporting.
- **Rust:** Rune's existing tests plus the new target's surface/input tests; the app's
  `cargo test -p runefin` continues to run on the host.
- **On the TV:** install/launch, a test pattern, the real Home and a detail page, D-pad and
  media keys, a 4K HDR film (start, HDR, audio, subtitles, seek, stop), suspend/resume,
  cold start, frame timing (`RUNE_FRAME_LOG`/the app's bench hooks).
- **No test hits the network:** mock at the `Client` boundary; the real server is a manual
  TV smoke, as today.
- **CI:** `scripts/check.sh` for the app, the Rune tests for the fork, a cross build and a
  `.tpk` size check. The TV itself is a manual gate.

## 9. Open decisions

1. **Go/no-go:** is the TV a first-class target, and does Phase 0 pass?
2. **Rune target vs app-only:** **resolved** — use Rune's existing raw-Wayland
   `LayerHost::from_window_handle` path behind a Runefin `tizen` Cargo feature and the
   `runefin-tizen` cdylib; no new Rune `target_os` arm is needed.
3. **AVPlay vs HTML5:** AVPlay for the native target; the web app keeps the browser player.
4. **Video plane:** AVPlay under the window with a hole (recommended) vs importing frames
   into Rune/GLES (loses HDR and adds a copy).
5. **UI resolution:** 1920×1080 first; use the TV's 4K UI plane only if the layout and text
   scale justify it.
6. **Architectures:** armv7 (`arm`) first; the target S90C reports `armv7l`. aarch64 remains the
   second build for newer TVs.
7. **Older TVs:** web only, or no package.
8. **Store:** the package id/version flow and the release signing owner.

## 10. Dependencies

Build only:

- .NET 8 SDK, `Tizen.NET.Sdk/1.2.1`, TizenFX `12.0.0.18510`.
- A Tizen 6.0 rootstrap and C toolchain for the Rust target (Ubuntu host/container or the
  rootstrap packages); `cargo` targets `aarch64-unknown-linux-gnu`/`armv7-...`.
- `openssl` for certificate normalization; `rn-tizen` or the Tizen CLI for development
  signing/install.

Runtime, provided by the TV:

- The Tizen .NET runtime, EFL/Elementary, Evas/EGL/GLES, AVPlay.
- Rune and its direct GLES/EGL backend (`glow`, `khronos-egl` dynamic, `naga`) statically in
  `librunefin_tizen.so`; `libEGL`/`libwayland-egl` from the TV are loaded at runtime.

No async runtime, web view or second render stack is added. The app's existing crates and
the Rune feature set are reused.

## 11. Direct GLES migration and TV verification (2026-12-18/19)

- **Fork/backend host checks.** `cargo check -p rune --all-targets --features gles` passes;
  `cargo test -p rune-gpu --features gles-tizen --test gles_backend` passes 6/6 (fragment-origin
  readback, integer texture + group-1 uniform, vertical texture copy/offset, dynamic-offset/
  scissor state cache, lazy texture zero-init/chunked upload, partial-mip view refresh plus
  reset). Rune render suite under
  `--features gles`: 990 passed, 12 ignored, 13 failed; the failures are the pre-existing
  baseline/known issues on this host (atlas/prefix reset tests, compact-glyph 1-LSB parity,
  IGPU layer-spare policy, encoder/gpu-loss child tests, precompiled metallib/WGSL freshness,
  device-limit tests). The pass's two new failures (direct-write upload test assertion and
  backdrop blur sampling another mip of an attached render target) were fixed in `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1`;
  no GLES-specific failure remains.
- **Runefin app checks.** `scripts/check.sh` passes: guardrails, formatting, clippy `-D
  warnings`, `jellyfin-api` 55 passed, `seerr-api` 25 passed, `runefin` 524 passed / 27
  ignored, `runefin-tizen` 4 passed, and optimized host `cargo build --release -p runefin`.
  `cargo check -p runefin-web --target wasm32-unknown-unknown` passes.
  `scripts/snapshots.sh` rewrites the core PNGs with intended changes (focus-scale removal
  on big-screen cards/hub and the pin's 1-LSB render parity); `scripts/snapshots.sh --all`
  renders all 156 scenes successfully.
- **TV.** `packaging/tizen-native/build-shell.sh arm` builds the signed
  `packaging/tizen-native/out/org.runefin.app-arm.tpk`; `rn-tizen install --launch` installs
  on the S90C and the app stays alive with no GL/EGL errors or panics. `RUNE_GLES_PROFILE`
  on the S90C reports `renderer="Mali-G51"`, GLES 3.2, `ext_texture_view=false`,
  `ext_timer_query=true`, `swap_interval=1`, `compiles=0` on warm frames, and the fixed
  D-pad sequence meets the p95 <=16.7 ms / max <=32 ms target (details in
  `docs/plans/2026-12-18-gles-backend-optimization.md`). AVPlay playback, pause/resume, seek,
  OSD show/auto-hide and suspend/resume were exercised on the final build; steady player frames
  stay ~2-4 ms, while first OSD reveal and surface reattach still have one-off spikes. No TV
  screen-capture endpoint was available for pixel capture; visual checks used the committed
  core snapshots, the full `--all` render pass and code-path checks. Cold launch/first
  interaction spikes remain open for the next pass.
- **P7 visual detail polish (2026-12-18).** TV cards now draw a fully inset 2 pt focus edge on
  the rounded poster itself (vertical cards, Home wide cards and Seerr discover cards), so
  partial-outside strokes and parent/rail clipping can no longer cut or miss focus highlights.
  Missing-art placeholders on Tizen cards use the same 10 pt radius as the image shader, card
  progress is an inset rounded 3 pt track/pill instead of a square full-bleed edge, playlist
  edit badges leave the top-right Remove control clear, the selected-card check uses
  `on_accent`, cast focus rings are inset, and wide-card title/meta stay white on image chrome
  in both themes. Tizen frosted panels (shortcuts, card menu, player panels, pills and toast) use
  the solid card surface and skip backdrop blur, and the nav rail uses solid `bg` without blur,
  so nothing ghosts through where the TV has no blur. `scripts/check.sh` passes (524 tests,
  27 ignored; api 55; seerr 25; runefin-tizen 4; clippy/fmt/guardrails/release);
  `cargo check -p runefin --features tizen --all-targets` passes; the core snapshots
  `home`, `home-big`, `focus-card-big` and `rail-focus-big` are updated and all 156 scenes
  render. The final arm TPK is installed and launched cleanly on the S90C (no native error log).
  Repeated fixed D-pad sequence runs on the detail page measured median 13.33–14.55 ms per key
  frame with max 19.76–24.84 ms, 1 pass, 30–39 draws, 0 temporary FBOs/textures/copies/uploads
  and compiles=0. The residual first-reveal detail-section paint spikes still put the
  second-largest/p95-frame in some runs at 16.8–19.6 ms (slightly over the 16.7 ms target
  though under the 32 ms max gate), with the same pass/draw/resource counts as P0-P6.
- **AVPlay scrub speed (2026-12-19).** Seek requests now coalesce through a 70 ms
  latest-wins window, serialize on `player_seek_completed_cb`, and pause before the keyframe
  seek / resume after completion when playback was running. On the S90C (Ant-Man 4K HEVC
  DirectPlay): a playing seek dropped from ~745-933 ms total (call ~180-196 ms + completion
  wait ~563-737 ms) to ~234 ms (pause 9 ms + call 80 ms + completion wait 82 ms + resume
  63 ms). Six rapid preview/commit pairs issued four AVPlay seeks (two coalesced) with 60-123 ms
  completion waits, and no `-26476511`/error log; playback kept advancing after the burst.
  The control worker keeps pause/start/seek ordering behind an active seek and wakes teardown
  from the wait.
- **Known stale artifacts.** The fork-modified media `video.wgsl` has not been recompiled into
  the precompiled DXBC/Metal archives (`crates/rune-media-surface/shaders/dxbc/video.*.dxbc`,
  `dxbc_hash.rs`, `dxbc_table.rs`, `shaders/metal/video_native*.metallib`, `metal_table.rs`);
  regenerating them needs Windows FXC / macOS Metal. Tizen's AVPlay path does not use those
  artifacts. Compute pipelines and external texture bindings are intentional GLES-backend
  stubs (Runefin Tizen draws AVPlay behind a transparent hole).
- **Optimization pass (2026-12-18, P0-P6).** Fork commits through `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1` add backend profiling
  counters, the GL state/attrib/uniform cache, pooled FBOs and cached view aliases with
  direct same-format mip binding on sampled-only textures, lazy per-level texture
  zero-initialization, chunked/yielding worker uploads, Naga module reuse plus disk `glProgramBinary` caching, embedded frame phase
  timing, the Tizen flat scrim/ImageFast shader transform, bounded text shaping/prefetch,
  whole-frame Tizen redraws, default-on Reduced motion only when unset, route-aware image
  refresh/deferred cached Home artwork, simplified Tizen cards/cast/Similar, and queued AVPlay
  controls/cached clock. Final S90C sequence on the final pin: wall median 13.73 ms / p95
  14.57 ms / max 26.78 ms (an earlier run: 11.65 / 15.35 / 18.44 ms), one pass, 21-39 draws
  across detail sections, zero temporary FBOs/textures/copies/uploads, `compiles=0`.
  The P7 polish pass keeps those draw/resource counts (see the P7 bullet above) and updates
  the core card/focus snapshots; remaining cold-start, first-reveal paint, first OSD reveal and
  suspend-reattach spikes are recorded in the plan.

## 12. References

- `docs/research/36-tizen-9-packaging-2026-12-08.md` §7a–7c — the TV measurements, the
  .NET/EFL spike, the exact build/sign recipe and its traps.
- `docs/research/37-tizen-native-phase0-2026-12-13.md` — the native probe/toolchain phase.
- `docs/research/39-tizen-native-frame-profile-2026-12-17.md` — the pre-migration frame profile
  and what led to the direct GLES work.
- `docs/research/40-rune-upgrade-and-divergence-2026-12-17.md` — why the fork carries the direct
  GLES backend and the upstream divergence record.
- `docs/research/41-tizen-native-learnings-2026-12-19.md` — consolidated platform, performance,
  playback-profile, AVPlay-scrub and verification lessons.
- `docs/plans/2026-12-18-gles-backend-optimization.md` — the ordered optimization plan for the
  direct GLES backend (measurement harness, caching/presentation/shader/upload workstreams,
  renderer fast paths, P7 visual polish and the AVPlay scrub follow-up).
- `packaging/tizen-native/README.md` — build, sign, install, profiling and gotchas.
- `docs/design.md` — the app contract; `docs/engineering.md` §8 — the web build and its
  measured limits.
- Rune `crates/rune/src/platform/embed.rs` — the host-owned-window frame host this design
  extends; `crates/rune-gpu/src/gles` — the direct EGL/GLES backend; `platform/web` — the
  current browser target; `rune-media` — the player surfaces.
- `AGENTS.md` — the Rune pin, no-blocking, test and snapshot rules.
- KROMA, “How we made React Native run natively on Samsung TVs” — the .NET shell + native
  library model and the 1.2 s vs 2.1 s / 50 fps reference numbers.
