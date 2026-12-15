# Runefin on Tizen TV — native target design

Status: **proposed**. Phase 0 (a wgpu surface on the TV's EFL GLView) is the go/no-go.
Nothing here changes the shipping web or desktop targets until that phase passes.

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
- Creates the `GLView` (the spike's `elm_win_resize_object_add` path) and passes its pointer
  to `runefin_tizen_start`. The library owns the `Evas_GL` context and all drawing.
- Drives a 60 Hz `EcoreAnimator` (or an `Ecore` timer calibrated to the display) calling
  `runefin_tizen_frame`; a frame that reports no damage skips presentation.
- Forwards `KeyDown`/`KeyUp` (D-pad, Back, media, colour keys) and pointer events to the
  C ABI. The app's key handling stays in `crates/runefin` (`on_key`, `tv_focus`).
- Forwards `OnPause`, `OnResume`, `OnTerminate` and window resize.
- Sets the AVPlay display rectangle and the transparent hole from the rect the library
  reports; it never draws app UI itself.
- The shell contains no product logic and no network code.

### 4.2 C ABI

`crates/runefin-tizen` (a new `cdylib` crate) exports:

```c
typedef struct {
    int width;
    int height;
    float scale;        /* Evas scale, for 10-foot layout */
} RunefinTizenConfig;

int  runefin_tizen_start(void *glview, const RunefinTizenConfig *config);
void runefin_tizen_frame(void);
void runefin_tizen_resize(int width, int height);
void runefin_tizen_key(int key, int pressed, int repeat);
void runefin_tizen_pointer(int x, int y, int state);
void runefin_tizen_video_rect(int x, int y, int width, int height, int visible);
void runefin_tizen_pause(void);
void runefin_tizen_resume(void);
void runefin_tizen_stop(void);
```

`runefin_tizen_start` returns non-zero only when the GPU and the first surface are ready.
All functions are main-thread only; the shell calls them from EFL callbacks. The Rust side
keeps the app state behind a `RefCell`/`Mutex` on that thread and never blocks it: network
work stays in `Latest` task workers on native threads.

### 4.3 Rune embedded host

Rune already has the right base: `crates/rune/src/platform/embed.rs` hosts a renderer in a
window the host owns (Android `ANativeWindow`, Apple `CAMetalLayer`) and exposes
`LayerHost::frame()` for a host-driven frame loop. The Tizen target adds a `target_os =
"tizen"` arm:

- **Surface.** From the `ELM GLView`'s `Evas_GL`, obtain the EGL display/context/surface (or
  the underlying `wl_surface`) and create a wgpu surface with
  `create_surface_unsafe`/`RawHandle`. This is the Phase 0 unknown.
- **GPU.** wgpu GLES on the Mali-G51; no Vulkan assumption. The web build already proves
  Rune's renderer on WebGL2 on this GPU; a native GLES context should be at least as good.
- **Frames.** `frame()` renders into the surface and returns whether anything changed plus
  the next deadline. The shell's animator calls it; no winit event loop on Tizen.
- **Input.** The shell maps Tizen key codes to `rune::KeyEvent`; the library feeds the app's
  `on_key` (or `AppHandle`/`Tx`) exactly as the web and desktop entries do.
- **Lifecycle.** Pause stops frames and releases the surface; resume recreates it. The app's
  `poll` keeps its state; no work on the UI thread.
- **Entry.** `crates/runefin-tizen` builds the same `AppSpec` (init/setup/poll/on_key/view)
  with a Tizen `run` that uses the embedded host instead of `rune::App::run`/winit.

The app's screens, state and theme are shared unchanged. The platform selection is by
`cfg(target_os = "tizen")` for the player, storage, downloads and services, as the web
target already selects its modules.

### 4.4 Video and compositing

AVPlay is the reason the port is worth doing: it decodes 4K HEVC/HDR on the TV's hardware
and starts in under a second, with no server transcode.

- `player_tizen` implements the existing `Player` API over the native AVPlay C API
  (`player_avplay.h`): open, prepare, play/pause, seek, rate, volume, duration, position,
  buffering, errors, audio/subtitle track selection, and the stop path.
- The video is a TV plane **below** the app window. The shell makes the window alpha; the
  library reports the video rect, and the shell sets the AVPlay display rect and keeps the
  rest of the window's background opaque. The reference is react-native-tizen's
  `VideoHoles`/`VideoWindow` code.
- Text subtitles stay Rune's overlay (as web); image subtitles (PGS/VobSub) use AVPlay's
  subtitle support if the TV exposes it, otherwise the track is listed with the existing
  "desktop app" explanation.
- Playback reporting is unchanged: the app still sends start/progress/stopped with the final
  position; the position comes from AVPlay.
- The OSD, next-up card and all panels stay Rune, drawn over the video plane.

### 4.5 Frame loop and performance

- 60 Hz target, 16.7 ms budget. Rune's `frame()` presents only when the app reports damage;
  an idle screen draws nothing (the same contract as `poll`).
- No synchronous I/O on the UI thread. `Latest` runs on native threads; the API calls are
  ordinary blocking Rust on those threads, so the web transport problem disappears.
- First frame target: **< 1.5 s** on the S90C (the web app's wasm compile alone was ~2.2 s;
  KROMA measured 1.2 s for their native shell against 2.1 s web on a 2024 The Frame).
- Video start target: **< 1 s** for a 4K HEVC/HDR file, direct via AVPlay.
- D-pad: no frame over 32 ms; 60 fps at rest.

## 5. Build, sign, install

The spike's recipe is the base; see `docs/research/36` §7c for the exact commands.

Shell:

```sh
# .NET 8 SDK + Tizen.NET.Sdk; no Tizen Studio
dotnet build -c Release          # bin/Release/tizen80/<id>-<version>.tpk
```

Manifest:

```xml
<manifest package="RunefinTv1.Runefin" version="0.5.1" api-version="6.0"
          xmlns="http://tizen.org/ns/packages">
  <profile name="tv" />
  <ui-application appid="RunefinTv1.Runefin" exec="Runefin.dll"
                  type="dotnet" launch_mode="single" hw-acceleration="on" ...>
    ...
  </ui-application>
</manifest>
```

Rust:

```sh
cargo build --release --target aarch64-unknown-linux-gnu   # or armv7-...-gnueabihf
# Tizen 6.0 rootstrap sysroot, cdylib, link EGL/GLES/AVPlay/EFL
```

Copy `librunefin_tizen.so` into the `.tpk`'s `lib/` (the Tizen loader finds it; the shell's
`DllImport("runefin_tizen")` resolves it). Confirm the TV's architecture first; the RN
tooling supports both armv7 and aarch64, so build the one the TV reports.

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
| Rune's embedded host is Apple/Android-gated | Medium | Add a `tizen` arm to `embed.rs`; reuse `LayerHost`/`frame()` |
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
2. **Rune target vs app-only:** add the Tizen arm to the Rune fork (recommended; reuses the
   embedded host) or write an app-local embed? The fork is cleaner and keeps the web/desktop
   backends together.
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
