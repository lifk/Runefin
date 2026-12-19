# Tizen native app — consolidated learnings (2026-12-19)

Status snapshot for the Samsung S90C (`TQ77S93CATXXC`, Tizen 9.0, `armv7l`, 1920×1080
60 Hz surface, Mali-G51 GLES 3.2). The direct first-party EGL/GLES backend, its P0–P7
optimization pass, the native playback profile and the AVPlay scrub work are landed. Runefin
pins fork commit `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1` (fork branch
`clean/2026-12-18`, based on upstream `fe288ae75d`); the app-side polish, playback-profile
and seek-coalescing changes are on top of that pin.

This file is the readable lesson index. The contracts and full measurements remain in
[`docs/design-tizen-native.md`](../design-tizen-native.md) §4–§12 and
[`docs/plans/2026-12-18-gles-backend-optimization.md`](../plans/2026-12-18-gles-backend-optimization.md);
the build/sign/install recipe is in [`packaging/tizen-native/README.md`](../../packaging/tizen-native/README.md).

## 1. Why the native target exists

The Tizen 9 web app works, but its engine (Chromium 120 on a 4-core Mali-G51) has ceilings
that tuning cannot remove:

- No JSPI, so every API call outside Rune task work is a blocking XHR. A first Home load
  measured 0.5–1.1 s frozen frames; blocking images did not hide the cost.
- The browser decodes HEVC but cannot present it (`drawImage`/`texImage2D` read black and
  `requestVideoFrameCallback` never fires). A 4K HDR title therefore needs a server transcode
  whose first progressive MP4 fragment takes ~10–35 s.
- The browser owns the process. Only a native player using AVPlay gets hardware HEVC/HDR
  decode and a sub-second start without a server transcode.

The browser web target and its Tizen .wgt remain the fallback for older TVs. The native target
is the .NET/ElmSharp shell plus the shared Runefin Rust UI in a `cdylib`, using Rune's embedded
Wayland host and a direct GLES backend.

## 2. Platform facts and traps

- **Architecture:** the S90C reports `armv7l`; `arm` is the first target. `aarch64` is built
  separately for newer TVs. Tizen's Rust targets are standard Linux targets, not
  `target_os = "tizen"`.
- **No Vulkan ICD:** the Vulkan loader and Wayland WSI layer exist on the TV, but there is no
  Mali Vulkan ICD. The app must target GLES/EGL; upstream's direct Metal/DX12/Vulkan/WebGPU
  backends cannot replace the fork's GLES path on this set.
- **EGL display selection:** Tizen 9's Bifrost EGL lacks `EGL_EXT_platform_wayland`.
  `eglGetDisplay(NULL)` exposes only 28 pbuffer configs; the window-capable configs (16 on the
  S90C) are on `eglGetDisplay(wl_display)`. The embedded host registers the raw
  `wl_display` from the ElmSharp window, creates a `wl_egl_window` and an EGL window
  surface, and requests transparent alpha when advertised.
- **Native environment:** .NET's managed `Environment.SetEnvironmentVariable` does not
  update the native environment seen by `std::env::getenv`. Set `RUNE_GPU_BACKEND=gl` and
  the Tizen defaults from native Rust inside `runefin_tizen_start`.
- **Frame loop:** do not use `EcoreAnimator` for the app. Its overdue 1/60 s tick starved
  Ecore's fd polling and delayed Evas key events by ~20 s. The host returns a next-check delay
  from `runefin_tizen_frame` and reschedules an `Ecore` timer; idle screens draw nothing,
  while input/resize wake immediately. Animation frames are paced 16.667 ms apart with the
  deferred EGL buffer wait between frames. Call `window.PullUp()` and `window.Active()` on
  show/resume for keyboard focus.
- **Geometry and scale:** ElmSharp reports 1×1 `Window.Geometry` before realize. Fall back
  to `Window.ScreenSize` for the initial surface, and apply the computed host scale (1920×1080
  / 720 = 1.5) to the runtime and art scale on start and resize; otherwise images are fetched
  at 360 px and look pixelated.
- **AVPlay is a plane below the window:** the shell sets `Window.Alpha = true` and hands its
  window handle to the library. The `tizen` view skips Rune's video surface and black fill,
  reports the laid-out video rect in logical points, and the library sets AVPlay's display
  mode to `DST_ROI` in physical pixels. The initial EGL config reported only `Opaque`;
  the fork's `PreMultiplied` fix makes the video plane visible behind the transparent OSD.
- **Image subtitles:** declare PGS/VobSub image formats `External` in the shared native
  profile so the server does not burn them into a transcode. Desktop extracts and renders them
  locally; Tizen still needs AVPlay/on-device extraction support, so an image track currently
  fails with the existing explanation rather than forcing a transcode.
- **Build/runtime gotchas:** use the Samsung Partner certificate whose device profile lists
  the TV DUID; normalize the Apps2Samsung `.p12` indefinite-length ASN.1 files with OpenSSL
  before `rn-tizen` signs them. Keep Rune's `jpeg` feature enabled in Runefin's
  `Cargo.toml` or JPEG posters fall back to 27×17 placeholders. Set `SlideMode = None` and
  wrapping on the shell's error label; the default slides long text. `runefin` keeps
  `unsafe_code = "forbid"`; raw handles and FFI stay in `crates/runefin-tizen`.

## 3. Frame budget and UI learnings

- **What was actually slow on the S90C:** backdrop blur passes were ~80–90 ms on the detail
  Back pill and per-label blurred text shadows were ~24 ms on animated redraws. Gradients that
  used the general uber shader inflated draw counts and pipeline switches; the hot pinned set
  covered only `ImageFast`, `RectOpaque` and `RectFast`. Damage planning
  (`prepare_draw`) and runtime phases also exceeded budget on scrolling frames.
- **Direct GLES architecture:** the backend translates WGSL through Naga to GLSL ES 300/310/320,
  executes command buffers synchronously under one GL lock, keeps an `ExecState` state/attrib/
  uniform cache, pools FBOs, caches view aliases, binds same-format mip sub-views of
  sampled-only textures directly with cached base/max levels, lazily zero-initializes texture
  levels, chunks large worker uploads with off-UI-thread yields, reuses Naga modules, and uses
  a disk `glProgramBinary` cache. The swapchain still renders to an internal texture/FBO and
  blits with reversed Y; direct-to-window was rejected because of orientation, sRGB/blend
  targets and the transparent AVPlay plane. Compute and external-texture paths are intentional
  stubs because AVPlay is the video plane.
- **Tizen paint policy:** the host enables Reduce Transparency; `theme::TvPaint` makes box
  shadows, chip sheens and radial glows no-ops on `tizen`, replaces scrim gradients with flat
  translucent fills (including `t_soft_scrim`), uses a flat offset text shadow without a
  wrapper layer, and skips Tizen blur layers. Frosted panels, pills, the nav rail and toast use
  solid/opaque surfaces on Tizen so content cannot ghost through without blur.
- **Visual detail polish (P7):** focused cards use a fully inset 2 pt focus edge on the rounded
  poster itself (vertical cards, Home wide cards, Seerr discover cards), so rail viewports and
  rounded corners cannot clip or cut the highlight; cast portraits use inset focus rings.
  Missing-art placeholders match the image shader's 10 pt radius; card progress is an inset
  rounded 3 pt track/pill; playlist edit badges leave the Remove control clear; selected checks
  use `on_accent`; wide-card title/meta stay white over dark image chrome in both themes.
- **Measured results:** fixed detail D-pad sequence (`Up x4, Down x4, Right x3, Left, Down,
  Right, Left`) on the final pin — wall median **13.73 ms**, p95 **14.57 ms**, max **26.78 ms**
  (an earlier run 11.65 / 15.35 / 18.44 ms), **1 pass**, 21–39 draws, zero temporary FBOs/
  textures/copies/uploads, `compiles=0`. P7 runs: median **13.33–14.55 ms** per key frame, max
  **19.76–24.84 ms**, 1 pass, 30–39 draws, same zero-resource counts, `compiles=0`. Backend
  profile reports `renderer="Mali-G51"`, GLES 3.2, `ext_texture_view=false`,
  `ext_timer_query=true`, `swap_interval=1`.
- **Remaining frame gaps:** cold launch/first interaction still has 60–139 ms frames while
  network/artwork warm; first OSD reveal reached ~33 ms in an early cold run (<=~13 ms in the
  final warm check); surface reattach after suspend/resume hit a one-off ~152–207 ms present
  wait; residual first-reveal detail-section paint spikes put the p95/second-largest frame at
  16.8–19.6 ms in some runs (slightly over 16.7 ms, under the 32 ms max gate). Artwork cache
  validation now trusts the JPEG/PNG/GIF end marker plus cached wash instead of decoding twice;
  native image workers idle after cache hit instead of spinning ~9 s CPU each at startup.

## 4. Playback negotiation (native device profile)

- `Client::device_profile()` now advertises Matroska/MP4/MOV/AVI, H.264/HEVC/AV1/VP9/MPEG-4/
  VC-1, AC-3/E-AC-3/DTS/TrueHD/FLAC/PCM and the usual audio codecs, up to **1 Gbps**, plus
  `mov_text`/VTT subtitle formats.
- **Dolby Vision:** files with an HDR10, SDR or HLG base layer direct-play as that base layer
  (`DOVIWithHDR10`, `DOVIWithHDR10Plus`, etc.). Only plain `DOVI` without a compatible base
  layer is declined to the transcoder. The app does not render the DV metadata layer itself.
- **Image subtitles:** declared `External` instead of being burned in by the server.
- **Server matrix result:** on the home server's 414-movie `PlaybackInfo` check, the first 200
  samples moved from 134 DirectPlay / 66 Transcode to **198 DirectPlay / 2 Transcode**; across
  all 414 the profile gives **409 DirectPlay / 5 Transcode**. The five remaining are three plain
  `DOVI` profile 5 files (expected), one item with no media metadata, and one Blu-ray folder
  rip. On the S90C, a Dolby Vision MKV (`DOVIWithHDR10`) and MP4 (`DOVIWithHDR10Plus`) both
  played as `DirectPlay` with advancing position and no error log.
- The OSD **Why?** line surfaces the server's `TranscodeReasons` when present. Keep the profile
  in sync with both desktop and Tizen capabilities, and verify with PlaybackInfo samples rather
  than assuming that support in one player means support in the client.

## 5. AVPlay playback and scrubbing

- AVPlay calls run on one ordered `avplay-controls` worker, never on the UI frame. Position
  and duration are cached atomically and refreshed every 100 ms; teardown wakes the worker so
  it joins promptly.
- **Seeks are asynchronous and single-flight:** `set_play_position` rejects another seek (or
  pause/start) until `player_seek_completed_cb`. The worker serializes one seek at a time,
  coalesces a 70 ms burst latest-wins (six rapid preview/commit pairs issued four seeks, two
  coalesced), and keeps non-seek controls in order. While playing, it pauses before the
  keyframe seek and resumes after completion. On the S90C (Ant-Man 4K HEVC DirectPlay) a
  single playing seek dropped from ~745–933 ms total (call ~180–196 ms + completion wait
  ~563–737 ms) to **~234 ms** (pause 9 ms + call 80 ms + completion wait 82 ms + resume 63 ms).
  Rapid-scrub completion waits were 60–123 ms, no AVPlay `-26476511` or error log appeared, and
  playback kept advancing after the burst.
- While an in-app player is active but its OSD is hidden, direction keys must fall through to
  the player handler rather than being swallowed by the underlying route, so the first D-pad
  press reveals the OSD and scrubs/seeks immediately.
- Playback reporting is unchanged: start, periodic progress and stop carry the server
  `PlaySessionId`, `PlayMethod` and final position; Tizen gets position from AVPlay.

## 6. Verification workflow and cleanup

- **App checks:** `scripts/check.sh` passes guardrails, fmt, clippy `-D warnings`,
  `jellyfin-api` 55, `seerr-api` 25, `runefin` 524 passed / 27 ignored, `runefin-tizen` 4,
  and release build. Also run `cargo check -p runefin --features tizen --all-targets` and the
  wasm check; `cargo test -p rune-gpu --features gles-tizen --test gles_backend` covers 6/6
  GLES cases on the fork.
- **Snapshots:** `scripts/snapshots.sh` updates core PNGs only for intended UI changes;
  `scripts/snapshots.sh --all` renders all 156 scenes. Inspect Tizen-feature renders across
  cards, shelves, search, playlist edit, detail, Seerr, shortcuts and modal panels in addition
  to the committed desktop set.
- **TV install:** `packaging/tizen-native/build-shell.sh arm` builds the signed arm TPK;
  `rn-tizen install ... --launch` signs, installs and launches it over sdb. Verify the launch
  log has no GL/EGL errors or panics, then exercise D-pad, detail, playback pause/resume, seek,
  volume/OSD and suspend/resume.
- **Profiling on the TV:** create `/home/owner/.cache/runefin-native-profile` to enable the
  host and backend logs (`/tmp/runefin-tizen-profile.log`,
  `/tmp/runefin-gles-profile.log`, plus the removable
  `/home/owner/.cache/runefin-gles-profile-cache`). Remove the marker, logs and profile cache
  after profiling so the production launch uses the normal cache/instrumentation state. No TV
  screen-capture endpoint was available; visual checks use committed core snapshots, the full
  `--all` render pass, Tizen-feature renders and code-path checks, while frame timings come
  from the logs.
- **Known stale artifacts:** the fork-modified media `video.wgsl` is not recompiled into the
  precompiled DXBC/Metal archives; regeneration needs Windows FXC / macOS Metal. Tizen uses
  AVPlay and does not consume those artifacts. Compute and external texture bindings are
  intentional GLES stubs.

## 7. Open gaps for the next pass

- Cold launch/first interaction and first HTTP/image warm-up frames.
- First OSD reveal and suspend/resume surface-reattach one-off present/layout spikes.
- Residual detail first-reveal paint p95 slightly over the 16.7 ms target in some runs.
- On-device image-subtitle extraction for AVPlay (PGS/VobSub/DVB); the shared profile already
  marks them `External` so they do not force server transcodes.
- A TV screenshot/capture path if visual verification is to go beyond snapshots and logs.
