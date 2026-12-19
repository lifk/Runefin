# Direct GLES backend optimization — 2026-12-18

Follow-up to the direct EGL/GLES migration in `docs/design-tizen-native.md` §4.3/§11 and
`docs/research/40-rune-upgrade-and-divergence-2026-12-17.md`. The backend is in the fork's
`crates/rune-gpu/src/gles/{mod,egl,resources,shader,command}.rs` (Rune fork `clean/2026-12-18`,
pin `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1` after this plan's P0-P6 changes). Runefin owns the Tizen host and the
`tizen`/hot-pipeline env setup in `crates/runefin-tizen/src/lib.rs`.

## Goal

Turn the verified direct GLES backend into a 60 Hz TV renderer with enough headroom to keep the
current UI smooth and then spend the remaining budget on visual quality:

- **Static screens:** zero GPU frames when idle; input-to-present under two frames.
- **D-pad scrolling/navigation:** p95 frame wall time <= 16.7 ms, no frame > 32 ms; steady-state
  typical frame <= 12 ms to leave headroom for 60 Hz jitter.
- **Startup:** no runtime shader/pipeline compilation on first frame or first D-pad press; cold
  launch stays < 1.5 s (current target).
- **Playback UI:** AVPlay video plane + OSD stays within the same frame budget; suspend/resume and
  the transparent video hole remain correct.
- **Visuals:** only re-enable or add expensive effects after the common path has measured headroom.

These are targets, not current claims at the start of the pass. The final S90C measurements on
the optimized backend are under **Completion status** below: the fixed warm D-pad sequence meets
the p95 <= 16.7 ms and no-frame-over-32 ms targets, while cold-start/first-paint spikes and
first-time AVPlay OSD/resume surface costs remain outside that sequence. P7 visual polish landed
on 2026-12-18, and the AVPlay scrub follow-up landed on 2026-12-19; both are recorded below and
in `docs/research/41-tizen-native-learnings-2026-12-19.md`.

## Step 0: measurement harness (do this before tuning)

The previous profile instrumented embedded `LayerHost::frame()` temporarily, but embedded frames
do not fire Rune's `on_frame_encoded`/`on_frame_stage` hooks. Make the measurement repeatable
and cheap first:

1. **Backend stats, env-gated.** Add `RUNE_GLES_PROFILE=1` (compiled always, off by default) in
   `rune-gpu/gles` recording per frame: acquire/commands, `execute_commands` CPU time, submit,
   present CPU and `eglSwapBuffers` wall time, draw calls, render passes, pipeline/program
   switches, bind-group/full bind counts, temporary FBOs/textures created, copies, upload bytes,
   shader compile/link time, and GL error count. Use counters and a snapshot/dump rather than
   per-draw `eprintln!`; keep the existing `RUNE_GLES_LOG` path for debugging only.
2. **Host breakdown.** In `runefin-tizen` (or an upstreamable embed-host stats hook) record time
   around `runtime` (ingest/derive/poll), `prepare_draw`, `prepare_ui`, encode, GPU submit and
   present. Wire Rune's stage callbacks into the embedded host or add a small host-owned stats
   record; do not leave permanent timing in the hot path.
3. **GPU timing where the driver provides it.** Probe
   `EXT_disjoint_timer_query`/`GL_EXT_disjoint_timer_query` (and ES 3.2 query objects) at
   context creation. If present, time pass/draw groups with query objects and report after a fence;
   never insert `glFinish` into the shipped frame path. If absent, attribute via stage wall
   timings and test with an explicit baseline (e.g. a no-op/tiny frame vs full redraw).
4. **Route/state labels.** Label the measured sequence so frame numbers are tied to a screen and
   interaction: Home, detail scroll, library grid scroll, Search/keyboard, Settings, player OSD.
   A temporary view hook was useful before; make it env-gated or keep it in the TV test script.
5. **Repeatable TV pass.** Build `packaging/tizen-native/build-shell.sh arm`, install/launch with
   `rn-tizen install --launch`, drive a fixed D-pad sequence, capture `/tmp/runefin-native.log`
   and frame samples, and record the exact build/fork commit. Compare on the same screen and input
   sequence; report median/p95/max, not only the mean.
6. **Pixel correctness harness.** Add GLES integration cases in
   `crates/rune-gpu/tests/gles_backend.rs` for orientation/present, sRGB/linear view round trips,
   render-pass reuse, program/state-cache neutrality and upload alignment. A state-batching or
   caching change is only correct if rendering with and without the cache produces identical
   pixels.

## What the current backend costs

Observed in the 2026-12-17 pre-migration profile (still useful as a map, needs re-measuring):

- **`present` dominates scrolling frames:** ~40-80 ms (spikes ~100 ms) with 49-60 draws and 3-4
  passes; static frames ~4-6 ms. Removing gradient scrims collapsed draws to ~7-9 and `present`
  to ~10-17 ms. This conflates GPU work, swap blocking and any queued commands; the backend now
  presents through an internal texture/FBO and Y-flipped blit before `eglSwapBuffers`.
- **Draw count and pipeline switches track cost closely:** the general uber shader is used for
  gradients; only `ImageFast`, `RectOpaque` and `RectFast` are pinned. Switching to/from those
  splits batches. `ImageFast` still fell back to the four-tap GLES sRGB path when the prototype
  was measured.
- **CPU runtime is over budget even before the GPU:** `runtime` ~17-25 ms, `prepare_draw`
  ~5-15 ms (spikes up to 58 ms) on scrolling frames. The direct backend executes command buffers
  synchronously under one GL lock, so CPU encode/execution and GPU work cannot overlap today.

Concrete backend work visible in the current code (to be sized by Step 0):

- **Presentation:** `Surface::configure` creates an internal swapchain texture + FBO;
  `SurfaceTexture::present` binds read/draw FBOs, toggles `FRAMEBUFFER_SRGB`, does a full-screen
  Y-flipped `glBlitFramebuffer`, then `eglSwapBuffers`. It always renders offscreen.
- **Per-draw churn:** `execute_draw` allocates `HashMap`/`Vec`/sampler arrays and a
  `TempTextureGuard` per draw; calls `glUseProgram` every draw; binds every sampler and sets
  `TEXTURE_BASE_LEVEL`/`TEXTURE_MAX_LEVEL` on every sampled texture; re-sends viewport, scissor,
  front-face/cull, depth, color mask, blend, blend color, all vertex attrib pointers/divisors and
  buffer ranges every draw. There is no persistent GL state cache.
- **Temporary objects per draw/pass:** partial mip/array views allocate a new texture + FBO and
  copy every level on each draw (`create_view_alias`); sRGB/linear view aliases allocate a texture,
  copy contents, then copy back at pass end (`render_view_alias`); every render pass creates,
  checks and deletes its FBO and resolve creates another FBO per attachment
  (`begin_render_pass_exec`/`end_render_pass_exec`).
- **Zero-init and uploads:** every buffer allocates a full zeroed CPU shadow and uploads zero in
  4 KiB chunks at creation; `zero_init_texture` creates a temporary FBO and clears every mip level
  for renderable textures, and allocates a zeroed `Vec` per mip level for non-renderable ones;
  `upload_texture_rows` resets pixel-store state and binds the texture per upload, and
  `Queue::write_texture` creates a default view every call.
- **Shader/pipeline startup:** `create_shader_module` parses and validates WGSL; then
  `compile_program` parses, validates and emits GLSL again for every pipeline, compiles/links
  inline, and has no program/shader cache (the pipeline cache is a stub). The three pinned
  pipelines cost a ~0.4 s compile frame on startup.

## Ordered workstreams

Each workstream ships as a standalone fork commit (with a Runefin pin bump when it changes the
Rune rev), with before/after measurements in this document or a dated TV measurement note.

### P0 — Measurement + correctness harness

Implement Step 0. Exit: one reproducible S90C command sequence records screen/stage timings,
draw/pass/switch counts, copies/uploads and frame wall distribution on the final pinned backend.
No tuning change lands without a before/after on that sequence.

### P1 — GL state cache and allocation removal (highest priority)

Target: remove per-draw driver calls and transient object churn on the common UI path.

- Replace `execute_draw`'s per-draw heap allocations with reusable scratch storage and fixed/index
  tables. Keep bound bind-group state keyed by bind group/version so unchanged groups skip rebinds.
- Add a persistent `ExecState` GL cache across draws and passes: current program, viewport,
  scissor, color mask, blend equation/factors/color, cull/front-face, depth test/func/mask,
  active texture unit, bound texture per unit + sampler, bound buffers per target/range, and
  vertex attribute formats/divisors/buffers. Invalidate precisely on destroy/resize/context
  changes and external state resets. Keep a correctness test that compares cached vs uncached
  rendering.
- Stop mutating `TEXTURE_BASE_LEVEL`/`TEXTURE_MAX_LEVEL` on every draw. Configure immutable
  storage/filtering once at texture creation and use sampler objects (or a cached view texture)
  for different views. Only bind/change what actually changed; prefer binding textures/samplers
  per bind-group change rather than every draw.
- Pool transient resources: FBOs keyed by attachment set + levels + size/format, reused across
  passes (skip `glCheckFramebufferStatus` after first success); view/alias textures keyed by
  (texture, base mip/count, format) and reused, with explicit invalidation on texture writes;
  delete retired GL objects outside the hot pass or at frame boundary. Use GLES 3.2 texture views
  (`glTextureView`/`EXT_texture_view`) if the S90C driver exposes them, with the pool fallback.
- Avoid per-draw `texParameteri` / `glBindSampler` loops when state is unchanged; bind only
  the sampler slots the program actually uses.

Exit: common UI frames have no transient FBO/texture allocation; draw/pass state-call count in
the profile drops materially; pixel tests pass; scrolling p95 improves or is unchanged after
isolating GPU work.

### P2 — Presentation path

Target: make the final frame cheap and keep alpha/sRGB correctness.

- Measure the split between the internal blit and `eglSwapBuffers` (including whether swap is
  waiting for GPU work). Add a swap/present mode that renders directly to the EGL window default
  framebuffer where possible, handling WebGPU/Naga Y orientation without the extra texture/FBO
  and testing sRGB behavior on the S90C config. Keep the offscreen path as the fallback if the
  EGL config cannot provide the required sRGB/alpha behavior.
- If offscreen stays: remove redundant FBO/sRGB toggles and state binds around the blit, evaluate
  blit vs a cached full-screen shader blit, and consider a double-buffered internal target so
  CPU command preparation can overlap the previous frame's GPU work. Do not add latency that
  hurts input-to-present; measure swap interval/FIFO behavior with and without double buffering.
- Validate transparent/premultiplied alpha and AVPlay plane compositing pixel-for-pixel after any
  present change (opaque fallback, player window/hole, suspend/resume).

Exit: present is measured separately from draw and GPU wait; static present cost drops; input
latency does not regress; video hole/alpha and screenshots remain correct.

### P3 — Shader/pipeline startup and cache

Target: no runtime shader compilation on first interaction; startup does not spend a 0.4 s compile
frame.

- Remove double WGSL parse/validation: cache parsed/validated `ShaderModule` data and generated
  GLSL keyed by source hash, entry point, pipeline constants, layout binding map and GLES version.
- Add a persistent program cache: `glGetProgramBinary`/`glProgramBinary` when the Mali driver
  supports it (validate format/driver/version and fall back to compile), and/or a disk cache of
  generated GLSL ES sources. Store in app data/cache with atomic writes; never block the UI thread
  on disk during a frame (load/warm at startup or worker).
- Pre-warm the pinned hot pipelines before the first interactive frame, ideally on a shared EGL
  context/worker if the driver supports shared contexts, with a bounded synchronous fallback.
  Keep pipeline count small and deterministic through `RUNE_GL_HOT_PIPELINES`.

Exit: first D-pad/scroll frame has no shader compile spike; cold start <= current time; cache miss
falls back cleanly and logs once.

### P4 — Zero-init and upload fast paths

Target: stop paying per-object and per-upload overhead for data the app never reads.

- Buffers: share one zero staging buffer (or use ES 3.1 `glClearBufferData` when available and
  use a bounded shared zero source/upload chunks on ES 3.0) instead of allocating a zeroed shadow
  and issuing 4 KiB `glBufferSubData` chunks per creation. Keep CPU shadow correctness for
  mapped/readback paths; allocate/update only when needed, and use `glBufferData`/orphaning or
  range uploads for dynamic UBOs.
- Textures: reuse one clear FBO; only clear renderable levels that actually need zero contents
  (track written/clear state or lazy-clear before first sample/render load); replace per-mip
  `Vec` zero allocations with a shared zero upload/PBO. Use immutable `glTexStorage2D` (already
  used) consistently.
- Uploads: cache pixel-store state, avoid creating a default view for `write_texture`, support
  tightly packed bulk uploads where possible, and use a reusable PBO/staging ring for large
  artwork uploads (fence-sync recycle off the hot path). Measure upload bytes/ms on artwork bursts.

Exit: texture/buffer creation and image upload no longer dominate startup/loading frames; GPU
memory and upload counters drop; readback/write tests still pass.

### P5 — Renderer fast paths, pipeline set and pass/draw reduction

Target: keep the Tizen UI on small pinned shaders and off the general uber shader, with fewer
draws/passes. These are fork `rune-render-core`/renderer changes plus the backend pipeline
selection.

- Verify and finish the `ImageFast` single-tap sRGB path on GLES (the 2026-12-17 prototype made
  `image_fast.wgsl` sample once and encode once for opaque images; it was not kept). Pair with
  `RUNE_GL_SRGB_IMAGE_FAST` and test correctness against the four-tap path.
- Add a small pinned linear-gradient pipeline (or tuned flat-fill replacement for Tizen
  `t_soft_scrim` gradients) so scrims do not use the general uber shader or split pinned runs.
  Keep the Tizen flat/translucent visual policy for shadows/glows/blur; compare TV captures and
  host snapshots for any intentional pixel change.
- Audit steady scroll/load pass counts (3-4 steady and 10-14 while detail loads were observed):
  collapse layers/scroll fades/overlays where equivalent, keep steady scroll at 1-2 passes, avoid
  redundant full-screen clears/scrim washes and unnecessary offscreen layers.
- Coalesce draws where pipeline/bind-group state allows; keep dynamic-offset UBO binds cheap
  (ring-buffer uniforms if the renderer produces per-draw data). Keep the pinned pipeline set
  compatible with the renderer's draw order so hot runs stay batched.
- Tune partial-damage/retained-paint policy for full-frame scroll: keep idle zero-frame and
  partial updates, but avoid damage planning that costs more than the saved GPU fill on a scroll
  frame. Measure planning cost vs drawn-pixel savings.

Exit: steady scroll draw calls and pipeline switches drop; p95 frame <= 16.7 ms with no frame >
32 ms on the fixed S90C sequence; snapshots are unchanged except intentional Tizen-only visuals.

### P6 — CPU runtime and frame pipeline

Target: get the CPU side under the 16.7 ms budget too and keep it off the UI-blocking path.

- Instrument and reduce `LayerHost::frame()` runtime phases and `EmbedDamage::prepare`,
  including screen build/layout/paint/motion allocations on scrolling screens. Add embed-host
  stage observability in the fork so this does not need throwaway patches again.
- Keep the no-blocking rule: image decode/network/disk on workers, main thread only applies
  results; reduce per-frame work for scroll (screen regeneration, clip/layout caches, damage
  bookkeeping).
- Only after CPU and GPU costs are attributed, evaluate overlapping CPU command building with the
  previous GPU frame (double-buffered targets) if it materially cuts wall time without adding
  objectionable latency. Keep single-buffered fallback and measure input latency explicitly.

Exit: `runtime` + `prepare_draw` no longer exceed the frame budget on the scroll sequence;
input-to-present stays at two frames or fewer.

### P7 — Visual quality with measured headroom

Only after P1-P6 leave headroom, spend it deliberately; every change gets TV screenshots and a
before/after frame sample.

- Use hardware sRGB textures/framebuffer conversion rather than shader encode hacks where it is
  exact on the S90C; check sRGB round-trip accuracy and gradients/dithering/banding.
- Improve common visuals that do not add full-screen cost: cleaner rounded corners/rings,
  text/edge sharpness under the TV's scale, focus/selection transitions, subtle shadow and
  gradient quality. Avoid opaque blur passes until a cheap filtered downsample-blur path is
  measured to fit; keep Reduce Transparency/Reduced Motion behavior and Tizen settings intact.
- Revisit backdrop/text blur or richer effects only with a measured <= 8 ms typical frame margin;
  compare fallback policy and never regress static/scroll/AVPlay budgets.

## Verification gates per change

- **Fork backend:** `cargo check -p rune --all-targets --features gles`;
  `cargo test -p rune-gpu --features gles-tizen --test gles_backend` (expand as above); render
  suite `cargo test -p rune --lib --features gles render::` (known baseline/stale failures must
  not grow; no GLES-specific failures).
- **Runefin:** `scripts/check.sh` (guardrails, fmt, clippy `-D warnings`, api/app/tizen tests),
  `scripts/snapshots.sh` (commit only intended pixel changes), wasm check, and the armv7 TPK
  build. No `todo!`/`unimplemented!`/`dbg!`/`unwrap()` outside tests; no new dependency without
  a `docs/design.md` line; Rune rev bumps standalone via `scripts/upstream-sync.sh`.
- **TV S90C:** `rn-tizen install --launch`; log has no GL/EGL errors or panics; fixed D-pad route
  sequence and scrolling frames record median/p95/max; check transparent AVPlay plane/OSD,
  suspend/resume, cold launch, and visual screenshots for any paint/shader change.
- **Acceptance:** static idle emits zero frames; scroll p95 <= 16.7 ms and no > 32 ms frame;
  first interactive frame has no shader compile spike; AVPlay UI stays in budget; pixel checks
  and snapshots pass.

## Immediate next actions

1. Land Step 0 counters/host timing and capture the direct-backend baseline on the fixed S90C
   sequence (include draw/pass/state-call counts and a detail-scroll frame breakdown).
2. Implement P1 persistent state cache + per-draw allocation removal + FBO/alias pools; measure.
3. Try P2 direct/window present (or optimized offscreen present) behind a switch; measure present
   vs GPU wait and check alpha/AVPlay behavior.
4. Land P4 zero-init/upload fast paths and P3 shader/program cache; verify startup and first
   input.
5. Then P5 pinned image/gradient/renderer fast paths and pass reduction, P6 CPU runtime/damage,
   and finally P7 visual polish against measured headroom.


## Completion status — P0–P7 and AVPlay scrub (2026-12-18/19)

P0–P6 are landed on fork `clean/2026-12-18` at `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1` (Runefin pins that rev). The S90C
measurements below were taken on `a71209d8c4d7de0026d0a9279f628a4bbb395cd5`; `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1` adds
the direct-write upload-test assertion fix and keeps direct partial mip views on
sampled-only textures (render-attachment textures stay on aliases so backdrop blur is exact).
P0–P6 kept the offscreen swapchain presentation and left visual polish (P7) untouched; P7 and
the AVPlay scrub follow-up are app-side changes on top of that fork pin and keep all P0–P6
draw/resource counts.

- **P0 measurement harness — landed.** `rune-gpu/gles/profile.rs` adds env-gated
  `RUNE_GLES_PROFILE` counters with `RUNE_GLES_PROFILE_FILE` TV logging (context/driver and
  extensions, draws, passes, program switches, groups, actual state changes, temp FBOs/textures,
  copies, upload bytes, lock wait, execute, present, blit, swap, shader compile time/count);
  `EmbedFrame` reports `runtime_us`, `prepare_us`, `render_us` and `submit_us`, and
  `runefin-tizen` logs frame wall/phase lines under
  `RUNEFIN_TIZEN_PROFILE`/`RUNEFIN_TIZEN_PROFILE_FILE`. Create
  `/home/owner/.cache/runefin-native-profile` on TV to enable both logs (written to
  `/tmp/runefin-tizen-profile.log` and `/tmp/runefin-gles-profile.log`) plus a removable
  `/home/owner/.cache/runefin-gles-profile-cache`. `cargo test -p rune-gpu --features
  gles-tizen --test gles_backend` passes 6/6.
- **P1 state cache and pools — landed.** `ExecState` caches program, viewport/depth/scissor,
  cull/front-face/depth/stencil/color-mask/blend/blend-color, sampler and texture-unit bindings,
  vertex-buffer attrib layouts and uniform/storage buffer ranges; FBOs are pooled by signature
  with `glCheckFramebufferStatus` skipped on reuse; sRGB/linear and view aliases are cached on
  the source texture and refreshed only when its content generation changes. Same-format mip
  sub-views of sampled-only textures bind the source texture directly using cached
  `TEXTURE_BASE_LEVEL`/`TEXTURE_MAX_LEVEL` instead of copying an alias texture; full views do
  too. Render-attachment textures keep copied single-level aliases for partial mips (mutating
  their base/max levels while rendering other mips in the same frame broke backdrop blur), as
  does format reinterpretation. A full view resets the sampled level window; the partial-mip
  test checks the mip fetch and full-view reset. Steady Tizen profiles show `fbos=0 textures=0
  copies=0`.
- **P2 presentation — profiled/evaluated, offscreen kept.** Present timing is split into lock
  wait, `set_surface`+Y-flipped `glBlitFramebuffer` and `eglSwapBuffers`. The S90C's
  `blit_ms` spikes (up to ~30 ms in interaction frames, ~180 ms in startup frames) are the GL
  wait for queued GPU draws, not a CPU copy; direct-to-window rendering was rejected because
  Naga's `ADJUST_COORDINATE_SPACE` orientation, sRGB/blend-target handling and the transparent
  AVPlay surface would need a separate per-pass shader/orientation path. On the final fixed
  sequence present CPU is 0.23-0.40 ms, blit 0.22-0.37 ms and swap 0.19-0.54 ms at swap interval
  1; swapping a texture with `glBlitFramebuffer` remains the one full-screen GPU pass to
  revisit if GPU fill becomes the limiter.
- **P3 shader/program cache — landed.** `ShaderModule` keeps the Naga-parsed/validated module
  and `ModuleInfo` so pipeline creation no longer parses/validates WGSL twice; programs are
  cached in memory by source/entry/constants/binding map and persisted with driver/GL-version in
  the key via `glGetProgramBinary`/`glProgramBinary` under the cache dir
  (`~/.cache/rune-gles` or `RUNE_GLES_CACHE_DIR`; TV profile mode uses the removable cache
  above). Host test twice with a temp cache confirmed first-run saves and second-run cache hits.
  On S90C: cold first launch compiled 9 programs while starting up; warm relaunch/interaction
  shows `compiles=0` and `shader_ms` only low-ms binary loads; first interactive D-pad frame
  after startup has no compile spike.
- **P4 zero-init/upload fast paths — landed.** Renderable-texture zeroing reuses pooled FBOs,
  non-renderable zero uploads use a shared 256 KiB zero block instead of per-mip allocations,
  and `GlesTextureInner` lazily zero-initializes missing mip levels on first sampling,
  LoadOp::Load, copy or partial upload while marking full-level uploads/render clears
  initialized; buffer zeroing uses the shared block. Large worker uploads are chunked (128 KiB
  texture bands with a 2 ms off-UI-thread throttle between lock holds, 256 KiB buffer chunks)
  and present/exec lock waits are profiled separately. In the app, decoded cached artwork calls
  `Pixels::warm()` so GPU upload starts on Rune's upload worker before a rail reveals it.
  `lazy_texture_initialization_zeros_unwritten_pixels_and_chunks_large_uploads` passes. TV
  upload frames: lazy-init removed the 15-45 ms texture-creation clear stalls; worker lock waits
  in steady interaction frames are ~0.01-0.05 ms.
- **P5 renderer fast paths and Tizen paint — landed.** `TvPaint::t_soft_scrim` on `tizen`
  uses the flat `t_scrim` fill (no two-stop gradient splitting pinned runs);
  `gl_image_fast_wgsl` adds the GLES single-tap sRGB opaque branch to `image_fast` when
  `RUNE_GL_SRGB_IMAGE_FAST` is set (pure transform test passes). Tizen cards drop the
  `clip_rounded` wrapper, inset edge/base outline, hover sheen, motion/animated-change tracks
  and focus scale; the rounded image shader draws the poster radius and a static white outline
  child marks focus. Card titles are single-line truncated, the root `focus_glow` is skipped,
  cast is capped at 10 with a memoized direct 76 pt rounded portrait button, and Similar is
  capped at 8. Cached Home artwork requests are deferred when startup opens a saved
  library/detail/live screen, and Home load completions now refresh only the current route's
  images; this removed the cached Home poster burst that previously evicted the Similar rail's
  textures. The Similar reveal now paints in ~18-25 ms with zero alias copies/uploads and
  horizontal moves measure ~10-15 ms. Fixed-sequence key frames: **1 pass, 21-39 draws across
  the detail sections (30-31 on the steady home/detail frames), 13-15/38 programs, 0 temp
  FBOs/textures/copies/uploads, compiles=0**.
- **P6 CPU frame pipeline and Tizen host — landed.** Embedded `FrameSummary`/`EmbedFrame`
  phase timing and Rune stage callbacks measure the hot path. `runefin-tizen` now defaults the
  Tizen env to `RUNE_WHOLE_FRAMES=1` (skip per-frame damage planning, still only drawing on
  input/timer/paint changes), `RUNE_SCROLL_PIXEL_SNAP=1` (stable whole-pixel scroll phase for
  PaintKeep), `RUNE_PAINT_TEXT_FILL_BUDGET_US=1500` and
  `RUNE_TEXT_PREFETCH_VIEWPORTS=8.0` (bounded synchronous text shaping plus background glyph
  prefetch). The host keeps Reduce Transparency on for Tizen and defaults Reduced motion only
  when the viewer has not chosen a setting (`state.config.reduce_motion.is_none()`); Settings
  still turns motion back on. Animation pacing uses the shell timer 16.667 ms after a frame so
  the TV's deferred EGL buffer wait stays between frames, key releases mark dirty only when
  `key_up` actually changed the UI, and Detail vertical navigation uses
  `scroll_into_view` instead of recentring the whole page. AVPlay controls (pause/play, seek,
  rate, volume/mute, audio-track select) are queued FIFO on an `avplay-controls` worker and
  position/duration are cached atomically and refreshed on that worker every 100 ms, so AVPlay
  calls no longer hold the UI frame; Drop sends a wake message so teardown joins promptly.
  `scripts/check.sh` passes (guardrails, fmt, clippy `-D warnings`, `jellyfin-api` 54,
  `seerr-api` 25, `runefin` 523 / 27 ignored, `runefin-tizen` 3, release build);
  `cargo check -p runefin-web --target wasm32-unknown-unknown` passes.
- **Final S90C result (2026-12-18).** On the official Tizen TPK the fixed D-pad sequence
  (`Up x4, Down x4, Right x3, Left, Down, Right, Left`) over its 14 steady key frames (after
  the first settling key) measured on the final pin: **wall median 13.73 ms, p95 14.57 ms,
  max 26.78 ms** (last 14: median 13.87 ms, p95 14.57 ms, max 26.78 ms). An earlier run of
  the same backend measured **median 11.65 ms, p95 15.35 ms, max 18.44 ms** (including the
  settling key: median 11.72 ms, p95 16.29 ms, max 18.44 ms); earlier runs measured p95
  13.5/15.7 ms and max 22.2-22.4 ms. Backend profile per key frame: **1 pass, 21-39 draws
  across the detail sections, 13-15/38 programs, exec ~1-3 ms, blit 0.19-0.38 ms, swap
  0.19-1.4 ms, lock wait <=0.05 ms, 0 temp FBOs/textures/copies/uploads, compiles 0**.
  Host frame phases on those frames: runtime ~7-14 ms, prepare ~0.1 ms, render ~1-4 ms,
  submit ~2-4 ms.
- **TV verification and remaining gaps.** The final TPK built with
  `packaging/tizen-native/build-shell.sh arm`, installed and launched on the S90C with
  `rn-tizen install --launch`; logs show no GL/EGL errors or panics. AVPlay playback from
  Detail, pause/resume, Left/Right seek, Up/Down volume/OSD and OSD auto-hide were exercised;
  steady player frames are ~2-4 ms wall, seek ~2.4 ms, and warm OSD/pause frames <=~7.4 ms.
  Suspend/resume was exercised by foregrounding Internet and relaunching Runefin: no frames
  were drawn while paused and the surface resumed with AVPlay still active. P7 visual polish
  landed afterward (below). Cold launch/first interaction after install still spikes (60-139 ms startup
  frames while network/artwork warm), the first OSD reveal after starting playback reached
  ~33 ms in one earlier cold run (<=~13 ms in the final check), and reattaching the surface
  after suspend hit a one-off ~152-207 ms present wait;
  no TV screen-capture endpoint was available, so visual verification used the committed core
  snapshots plus a full `scripts/snapshots.sh --all` pass (156 scenes) and code/path checks.

### P7 — Visual detail polish (2026-12-18)

Landed on the direct-GLES pin without changing the P0-P6 backend or adding any paint pass:

- **Card and overlay edges.** Tizen-focused cards use one fully inset 2 pt stroke on the
  rounded poster itself (`tv_focus_edge`): vertical cards, Home wide cards and Seerr discover
  cards. This replaces the old partial-outside outline that was cut at the art edge and adds
  the missing highlights on wide/discover cards; cast portraits use an inset focus ring.
  Missing-art placeholders on Tizen cards are rounded to the same 10 pt radius as the image
  shader, and card progress is an inset 3 pt rounded track/pill that cannot spill past rounded
  corners. Wide-card title/meta stay white over the dark image scrim in light mode, selected
  checks use `on_accent`, and playlist editing reserves badge space for the Remove control.
- **No ghost layers without blur.** Frosted panels (shortcuts, card menu, preplay/player
  panels), the toast and the nav rail use opaque `card`/`bg` on Tizen and skip backdrop blur;
  compact frosted pills use a 92% card tint. The page underneath can no longer read through
  panels on the S90C where Reduce Transparency removes blur.
- **Verification.** `scripts/check.sh` passes (guardrails, fmt, clippy `-D warnings`,
  `jellyfin-api` 55, `seerr-api` 25, `runefin` 524 / 27 ignored, `runefin-tizen` 4, release
  build); `cargo check -p runefin --features tizen --all-targets` and the wasm check pass.
  `scripts/snapshots.sh` updates `home`, `home-big`, `focus-card-big` and
  `rail-focus-big` for the intended card/focus changes; `scripts/snapshots.sh --all` renders
  all 156 scenes, and Tizen-feature renders were inspected across cards, shelves, search,
  playlist edit, detail, Seerr, shortcuts and modal panels.
- **S90C.** The rebuilt arm TPK installs and launches with no native error log. Repeated fixed
  D-pad sequence runs on the detail page measured median 13.33-14.55 ms per key frame (max
  19.76-24.84 ms), 1 pass, 30-39 draws, zero temporary FBOs/textures/copies/uploads and
  `compiles=0`. Residual first-reveal section paint spikes kept the second-largest/p95 key
  frame at 16.8-19.6 ms in some runs (slightly over 16.7 ms, still under the 32 ms max gate)
  with the same draw/resource counts as P0-P6. No TV screenshot endpoint remains available;
  the device check used the launch/error log, fixed key sequence and backend profile logs.

### AVPlay scrub follow-up (2026-12-19)

The playback-UI work continued on the app side without moving the Rune pin:

- **Coalesce and serialize seeks.** `set_play_position` rejects a second seek (and pause/start)
  until `player_seek_completed_cb`. The `avplay-controls` worker now keeps only the newest seek
  from a 70 ms burst window (latest-wins), runs one seek at a time, and keeps non-seek controls
  in order behind the active seek. While playing, it pauses before the keyframe seek and resumes
  after completion so the S90C does not block for the old long completion wait.
- **S90C result.** On Ant-Man 4K HEVC DirectPlay, one playing seek dropped from ~745–933 ms
  total (call ~180–196 ms + completion wait ~563–737 ms) to **~234 ms** (pause 9 ms + call
  80 ms + completion wait 82 ms + resume 63 ms). Six rapid preview/commit pairs issued four
  AVPlay seeks (two coalesced) with 60–123 ms completion waits, no `-26476511`/error log, and
  playback kept advancing after the burst. Teardown is woken from the wait so it joins promptly.
- **Checks.** `cargo test -p runefin-tizen` covers the coalescing/serialization state machine
  (4 tests, including the new cases); `scripts/check.sh` passes with `runefin-tizen` 4, and
  `docs/features.md` records the user-facing fast-scrub behavior.
