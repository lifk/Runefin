# Runefin on Tizen TV — native target design

Status: **Phase 0 surface stack, the Phase 1 .NET shell and AVPlay overlay playback run on the
S90C; the fixed 16.7 ms frame budget is still being tuned (detail-page scroll frames measure
~65–115 ms, dominated by GLES `present` plus gradient/general-shader draw splitting; see
`docs/research/39-tizen-native-frame-profile-2026-12-17.md`).** The target S90C reports `armv7l`,
so the 32-bit `arm` probe and build come first. Nothing here changes the shipping web or desktop
targets.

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

Not yet validated: a Rust `cdylib` on the TV, wgpu on the `Evas_GL` surface, AVPlay and its
compositing, frame timing. The react-native-tizen runtime proves the `.so` boundary on the
same TV generation; the spike proves the host and the GL surface.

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
│   · Rune embedded host (wgpu GLES -> Evas_GL/wl_surface)          │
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
  and `RunefinTizenConfig` to `runefin_tizen_start`. The library creates the wgpu GLES surface
  from those raw handles and owns all drawing; the `GLView` path stays a fallback if Evas
  overwrites the surface.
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
  registers the `wl_display` with Rune and `LayerHost::from_window_handle_app` creates the wgpu
  GLES surface from those handles.
- **GPU.** wgpu GLES on the Mali-G51; no Vulkan assumption. Tizen 9's EGL client extensions do
  not include `EGL_EXT_platform_wayland`, and `EGL_DEFAULT_DISPLAY` exposes only 28 pbuffer
  configs (no `EGL_WINDOW_BIT`). The window-capable display (28 configs, 16 with
  `EGL_WINDOW_BIT`) is the one returned by `eglGetDisplay(wl_display)`, so the embedded Rune
  path registers the raw display handle and `wgpu-hal` uses it for EGL on Wayland without
  requiring the platform extension. `runefin_tizen_start` selects `RUNE_GPU_BACKEND=gl` with
  native `std::env::set_var` (a .NET `Environment.SetEnvironmentVariable` does not update the
  native environment); the `tizen` Cargo feature links `rune/gles`.
- **Rune fork ceiling (2026-12-17).** Upstream Rune retired the vendored `wgpu`/`wgpu-hal`/`naga`
  stack and moved to direct Metal/DX12/Vulkan/WebGPU backends with no GLES backend. The fork is
  pinned at upstream `c7fd356877` (the last commit that still carries wgpu + GLES) merged into
  `clean/2026-12-17` as `ec2f6e8d31`; latest upstream (`ba666bb26b`, 1,057 commits newer at that
  point) cannot be merged without building a direct GLES backend. See
  `docs/research/40-rune-upgrade-and-divergence-2026-12-17.md` for the divergence numbers and the
  options; do not run `scripts/upstream-sync.sh` blindly until that decision is made.
- **Frames.** `LayerHost::frame()` renders into the surface and reports whether it drew,
  whether animation continues, and the next wake deadline. `runefin_tizen_frame` gates the
  call on input/dirty state, `animating`, the wake deadline and a worker-wake flag, and
  returns the milliseconds until the next check (0 while animating, a timer deadline, or a
  50 ms idle poll). The shell reschedules an `Ecore` timer with that delay; an idle screen
  consumes no GPU frames, and input/resize replace the timer with an immediate one. A frame
  blocks in GLES present for ~20 ms on the S90C, so `EcoreAnimator` is not used: its 1/60 s
  tick stayed overdue when every frame took longer, which starved Ecore's fd poll and
  delayed Evas key events by ~20 s. `window.PullUp()` and `window.Active()` are called on
  show and resume so the window owns keyboard focus.
- **Effects and motion.** The S90C GLES stack makes backdrop blur and offscreen text-blur
  layers disproportionately expensive: profiling the movie detail page measured ~90 ms for the
  Back pill's `backdrop_blur(12)` alone and ~24 ms for per-label `.blur(2.0)` shadows on
  animated redraws. The Tizen host turns on Rune's Reduce Transparency mode (dropping backdrop
  blur passes at paint time), the `tizen` feature skips those blur layers and gives frosted
  panels a stronger translucent fill, and `readable_text` uses a flat offset copy instead of a
  blurred shadow. The app's Settings → Reduced motion row is wired to `Cx::reduced_motion`, so
  a TV can land springs immediately if animation redraws still cost too much.
- **Input.** The shell maps remote keys to the stable `RUNEFIN_TIZEN_KEY_*` constants; the
  library translates them to `rune::KeyEvent` and feeds the app's `on_key`/runtime exactly as
  the web and desktop entries do. Pointer actions are translated the same way.
- **Lifecycle.** Pause detaches the surface; resume reattaches it to the stored Wayland
  handles. The app's `poll` keeps its state; no work on the UI thread.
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

The app's screens, state and theme are shared unchanged. Storage/history/checkpoint/home-cache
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
  playback.
- The video is a TV plane **below** the app window. The shell sets `Window.Alpha = true` and
  gives the player the ElmSharp window handle. The `tizen` in-app view skips the Rune video
  surface and full-screen black fill, reports its laid-out video rect in logical points, and
  the library sets AVPlay's display mode to `DST_ROI` with that rect in physical pixels. A
  transparent Rune swapchain is requested first with an opaque fallback if the GLES config has
  no alpha compositing mode. On the S90C the EGL config initially reported only `Opaque`; Rune
  fork `8b1f57f99` exposes `PreMultiplied` when the selected config carries an alpha channel, and
  the video plane is now visible behind the OSD at the reported ROI.
- Text subtitles stay Rune's overlay (as web); image subtitles (PGS/VobSub) use AVPlay's
  subtitle support if the TV exposes it, otherwise the track is listed with the existing
  "desktop app" explanation.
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

Measured on the S90C (1920×1080, 60 Hz surface, TV GLES):

- **Tizen paint budget.** `theme::TvPaint` routes box shadows, chip sheens and radial glows to
  no-ops on the `tizen` feature and replaces scrim gradients with flat translucent fills
  (`t_scrim`); desktop/web still use Rune's exact effects. Rune's Reduce Transparency mode skips
  backdrop blurs, and text shadows are a flat offset copy. A poster's 27×17 reveal wash is drawn
  only while its 120 ms fade is active.
- **GLES image path.** GLES has no sRGB texture-view alias, so Rune's exact four-tap sRGB image
  shader dominated full-screen redraws. Fork `fb3445209` adds `RUNE_GL_SRGB_IMAGE_FAST` (one
  hardware bilinear tap re-encoded once for opaque images), and `0c3940315` adds
  `RUNE_GL_HOT_PIPELINES` (only the small `ImageFast`, `RectOpaque`, `RectFast` pinned pipelines).
  `runefin_tizen_start` opts into both. The three small pipelines add one ~0.4 s compile frame on
  startup; scrolling the detail page dropped from ~150–350 ms/frame to ~65–115 ms/frame, with
  static frames ~18–22 ms. The remaining cost is full-screen redraw fill on the GPU's uber shader.
- **Frame breakdown (2026-12-17).** Embedded `LayerHost` frames were temporarily instrumented
  into `acquire`, `runtime`, `prepare_draw`, `prepare_ui`, encode, `submit` and `present`.
  Steady scrolling frames measured `present` ~40–80 ms (spikes to ~100 ms), `runtime` ~17–25 ms,
  `prepare_draw` ~5–15 ms (spikes up to ~58 ms), `submit` ~2–4 ms and encode <1 ms. Removing the
  two-stop Tizen `t_soft_scrim` gradients as an experiment collapsed 49–60 draw calls to ~7–9
  and `present` to ~10–17 ms, but that experiment needs re-measurement with the route log on a
  known scroll screen and must keep visual scrims. The next levers are: get scrolling frames off
  the general uber-gradient shader (flat fills or a small pinned linear-gradient path), fix
  `ImageFast`'s GLES four-tap fallback, reduce `EmbedDamage::prepare` work for full-frame
  animations, and profile the runtime phases. Embedded `LayerHost` currently does not deliver
  Rune's `on_frame_encoded`/`on_frame_stage` hooks. Details and the ordered next-step list live in
  `docs/research/39-tizen-native-frame-profile-2026-12-17.md`.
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
idle screens sleep instead of redrawing; full frame-pacing/visual sign-off and AVPlay remain
pending.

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
| **0. Surface (2–3 days)** | Rust `cdylib` + wgpu creates/clears the ELM GLView; loaded by the .NET shell. | A visible colour on the TV, `frame()` at 60 Hz, no crash. If this fails, stop. |
| **1. Host (1–2 weeks)** | Tizen arm in Rune's embedded host; C ABI; input/lifecycle; the existing app runs on the TV. | Home, detail and library screens; D-pad and Back; 60 fps; no frame over 32 ms. |
| **2. Video (2–4 weeks)** | `player_tizen` over AVPlay; OSD; audio/subtitle tracks; seek; reporting; video hole. | A 4K HDR film starts < 1 s, plays HDR with audio, seeks, stops, and reports progress. |
| **3. Package (1–2 weeks)** | Shell + Rust `.tpk`; signing; CI cross build; suspend/resume; cold start. | Clean install on the TV; cold launch < 1.5 s; suspend/resume; no crashes. |
| **4. Polish** | Perf, focus, edge cases, store package. | The TV experience is at least as good as the web app on every screen it kept. |

The web app stays the fallback throughout. If Phase 0 fails, the web app is the Tizen answer
and this document is closed.

## 7. Risks

| Risk | Impact | Mitigation |
| --- | --- | --- |
| wgpu cannot use the `Evas_GL`/`wl_surface` context | Blocks the port | Phase 0; fall back to raw GLES/`glow` and a custom wgpu surface, or stop |
| Rune's embedded host is Apple/Android-gated | Medium | Use the existing raw-Wayland `LayerHost` path behind the `tizen` feature; no new Rune arm needed |
| AVPlay plane/hole compositing is wrong | Video invisible or covers the OSD | Follow RN's `VideoHoles`; test with a local video before the server |
| Tizen 6.0 cross toolchain on this host | Build friction | Ubuntu container or the rootstrap packages; document the exact toolchain |
| Rune rev bump churn | Process cost | One standalone bump per phase; the app pin stays on a tested commit |
| Mali-G51 at 60 fps with wgpu GLES | Medium | Measure in Phase 1; the web renderer already held 60 fps on the same GPU |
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
   into wgpu (loses HDR and adds a copy).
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
- Rune and wgpu, statically in `librunefin_tizen.so`.

No async runtime, web view or second render stack is added. The app's existing crates and
the Rune feature set are reused.

## 11. References

- `docs/research/36-tizen-9-packaging-2026-12-08.md` §7a–7c — the TV measurements, the
  .NET/EFL spike, the exact build/sign recipe and its traps.
- `docs/design.md` — the app contract; `docs/engineering.md` §8 — the web build and its
  measured limits.
- Rune `crates/rune/src/platform/embed.rs` — the host-owned-window frame host this design
  extends; `platform/web` — the current browser target; `rune-media` — the player surfaces.
- `AGENTS.md` — the Rune pin, no-blocking, test and snapshot rules.
- KROMA, “How we made React Native run natively on Samsung TVs” — the .NET shell + native
  library model and the 1.2 s vs 2.1 s / 50 fps reference numbers.
