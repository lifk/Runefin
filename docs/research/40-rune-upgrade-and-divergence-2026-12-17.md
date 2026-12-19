# Rune upgrade and fork divergence — 2026-12-17

> **Update (2026-12-19):** resolved by merging upstream `fe288ae75d` as `3b2486b347` on
> `clean/2026-12-18` and adding a first-party direct EGL/GLES backend in `rune-gpu` (follow-up
> `6007bf66d9`). Runefin is pinned at `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1` (after the
> 2026-12-18 P0–P6 optimization pass; P7 visual polish, the native playback profile and AVPlay
> scrub are app-side). The original analysis below is kept as the decision record; see
> "Resolution" at the end and `docs/research/41-tizen-native-learnings-2026-12-19.md`.

Follow-up to `docs/research/38-rune-upstream-community-review-2026-12-15.md` and the Tizen
performance work in `docs/research/39-tizen-native-frame-profile-2026-12-17.md`.

## Summary

- **Latest upstream/dev cannot be taken by this fork today.** Between the previous merge base
  `b6160a39ed` (2026-12-15 21:37 +1100) and upstream/dev `ba666bb26b` (2026-12-18 09:09 +1100)
  upstream moved **1,251 commits and 12,526 files (+2,052,228/−1,402,158)**. Upstream retired the
  entire `wgpu` / `wgpu-hal` / `naga` stack and replaced it with direct Metal, DX12, Vulkan,
  WebGPU and Noop backends. Commit `a91e271e94` (`gpu(m2-g2): delete vendor/{wgpu,wgpu-hal,naga}`)
  alone deletes **664 files / 282,141 lines**; `rune-gpu` no longer has a GLES backend (`gles = []`
  is a deprecated no-op on latest dev). The Tizen target depends on GLES/EGL through the
  vendored `wgpu-hal` path.
- **Latest-upstream merge attempt:** merging `ba666bb26b` into the fork stopped with **41
  conflicted files** across the renderer/GPU split and removed vendor files; the merge was
  aborted so the tree stays buildable.
- **Upgraded to the last GLES-compatible upstream commit instead:** `c7fd356877` (2026-12-16
  16:16 +1100, 194 commits after `b6160a39ed`, the parent of the wgpu-deletion commit). This
  upgrade is committed on the fork as `ec2f6e8d31` on `clean/2026-12-17` and pinned in Runefin.
  It keeps the vendored `wgpu`/`wgpu-hal`/`naga` stack and the `rune-gpu` `gles` feature while
  picking up 194 commits of upstream fixes, tests and the direct-backend groundwork.
- **Remaining gap to latest upstream:** **1,057 commits** (`c7fd356877..ba666bb26b`) cannot be
  merged without either adding a GLES/EGL backend to the new direct `rune-gpu` architecture or
  reintroducing the retired wgpu stack on top of the reorganized crates.

## Metrics

| Point | Value |
|---|---|
| Previous pin / fork branch | `0c39403154` on `clean/2026-12-15`, merge base `b6160a39ed` |
| Previous fork delta vs `b6160a39ed` | 91 files, +1,232/−155 (63 commits) |
| Tizen-specific commits after the 2026-12-15 review | 7 commits, 14 files, +417/−48 |
| Latest upstream/dev | `ba666bb26b` (2026-12-18 09:09 +1100) |
| Latest merge attempt | 41 conflicted files; aborted (wgpu/GLES removed upstream) |
| Last GLES-compatible upstream | `c7fd356877` (2026-12-16 16:16 +1100), 194 commits after base |
| Merged fork commit | `ec2f6e8d31f68ac23cdd49c4e60d1295ac47b5dc` on `clean/2026-12-17` |
| New fork delta vs `c7fd356877` | 85 files, +1,198/−157 |
| Fork delta by area | `rune` 44 files +551/−46; render 29 files +272/−80; media 7 files +105/−15; vendored wgpu-hal 3 files +214/−15; PORTING.md +56/−1 |
| Upstream commits not taken | 1,057 (`c7fd356877..ba666bb26b`), later fully taken through `fe288ae75d` in the 2026-12-18 resolution below |

## What the c7fd upgrade changed and how conflicts were resolved

The merge had **14 conflicted files**, mostly where upstream removed the old parley/text gates or
reorganized shared configuration:

- **Text:** upstream retired the vendored `parley_engine` path in favor of its first-party text
  engine. Removed the fork's obsolete `parley-patches` feature/gates (`crates/rune/Cargo.toml`,
  `crates/rune-text/Cargo.toml` and the three text files); accepted upstream's text files.
- **Config/HDR:** upstream folded `RuntimeConfig` fields into `CoreConfig`. Added the fork's
  `hdr` field to `CoreConfig` instead, kept `App::hdr`/`Tx::set_hdr` and the HDR window/upload
  code, and kept the `wide_color` selection in `window/host/init.rs`. In
  `window/host/lifecycle/appearance.rs` kept Rune's design-height `window_scale` while upstream
  now computes `csd_radius` through `sync_corner_radius_points`.
- **Requests/input:** kept both the injected-key request queue (`SharedCore::key`) and upstream's
  new `request_release_surface_buffers` / `take_release_surface_buffers` methods.
- **Rendering:** adapted the GLES hot-pinned pipeline gate to upstream's
  `Renderer::pipeline_with_aux_blend`; added the fork's `UberKey.hdr` field to new constructors
  in `windfoil_warm.rs` and `effect_warm/web_tests.rs`.
- **Shaders:** the merged `video.wgsl` still contains the fork's HDR output scale/absolute-HDR
  branch. Regenerated all SPIR-V archives with `scripts/precompile-spv-shaders.sh` (67 shaders /
  72 entries, including media's 7 shaders). Kept the constant lines single-line so
  `rune-render/build.rs` freshness checks pass.
- **Removed obsolete tests:** upstream deleted `webgl_shader_tests.rs`; accepted the deletion and
  adapted `render/abi_tests.rs` to validate both `dual_wgsl(false)` and the fork's
  `dual_wgsl(true)` HDR variant with the new `rune_gpu::wgsl` validator.

Verification:

- Fork workspace: `cargo check -p rune --lib` and `cargo check -p rune --all-targets` pass
  (existing upstream warnings only).
- Runefin at the new pin: `scripts/check.sh` passes — guardrails, formatting, workspace clippy
  with `-D warnings`, `jellyfin-api` 54 passed, `seerr-api` 25 passed, `runefin` 521 passed / 27
  ignored, `runefin-tizen` 3 passed, and the optimized native build succeeds.
- `scripts/snapshots.sh` renders all 14 committed core views with **no PNG diffs** (upstream's
  text/renderer changes did not move the committed app pixels).
- `cargo check -p runefin-web --target wasm32-unknown-unknown` passes (existing warnings only).
- `packaging/tizen-native/build-shell.sh arm` still builds the armv7 Tizen TPK with the `tizen`
  feature and vendored `wgpu-hal` GLES patches. No on-TV run was done in this upgrade pass (TV is
  off); the upgraded TPK is the artifact for the next TV session.

## Why latest upstream is blocked

- `crates/rune-render` split into `rune-render-core` and `rune-render-fx`; `rune-host`,
  `rune-media-surface`, `rune-media-av`, `rune-text-fonts`, `rune-shell`, `rune-runtime-paint`
  and other crates were extracted; `rune` gained optional `full-runtime` / `flat-core`
  configurations.
- `rune-gpu` now owns direct backends (Metal/DX12/Vulkan/WebGPU/Noop) and uses precompiled
  SPIR-V/DXBC/MSL archives; `wgpu` 30, `wgpu-hal` and `naga` are no longer dependencies. There is
  no GLES/OpenGL backend in the direct stack, and Tizen on the S90C exposes GLES/EGL on Wayland
  rather than a usable Vulkan driver.
- The fork's Tizen GLES fixes live in `vendor/wgpu-hal` (EGL display from the Wayland
  `wl_display`, window-only EGL config fallback, `PreMultiplied` transparent composite alpha,
  deferred shader linking, GLES software-adapter guards) and in fork Rune code (`device/policy`,
  `platform/embed`, GL image/hot-pipeline fast paths). Porting these to the direct backend means
  writing a new EGL/GLES3 backend and its shader/bind layout path, not resolving merge conflicts.

## Upstream issue scan — direction (2026-12-17)

GitHub issue/PR scan of `anomalyco/rune` (open issues and targeted searches; issue data read
2026-12-17):

- **Intentional wgpu/GLES removal, not an oversight.** #5513 (merged 2026-12-10) had added a Linux
  OpenGL/GLES fallback backend; #7994 (merged 2026-12-15) made the first-party direct backends
  the default everywhere; #8098 (merged 2026-12-16, "zero vendored packages") then deleted
  `wgpu`/`wgpu-hal`/`naga`, removed all `[patch.crates-io]` entries, and left `gles`/`webgl` only
  as deprecated compatibility aliases. Rune now ships direct Metal, DX12, Vulkan, WebGPU and Noop
  backends plus a first-party WGSL→MSL/HLSL/SPIR-V compiler; there is no GLSL/ESSL output or
  GL/GLES backend in the current architecture.
- **#9357 "Graphics Compatibility for Older Hardware on Linux" (open, 2026-12-17, 3 comments,
  needs-design + escalated):** requests OpenGL ES 2.0/GL 3.1 or GLES 3.0 support. The maintainer
  bot's analysis says the current lean is to keep pre-Vulkan Linux hardware on `CpuPainter` (and
  close CPU-painter gaps) rather than re-introduce `wgpu`/`naga` or build a new GL/GLES backend
  and GLSL emitter; the issue is explicitly waiting on a human maintainer decision. No
  maintainer reply accepting GLES appears in the thread yet.
- **#8134 "Embedding a third-party wgpu renderer under the direct backends" (open, 2026-12-17,
  needs-design + escalated):** a downstream app in the same position asks how to keep using
  `wgpu` after #8098. The triage says sharing Rune's Vulkan/DX12 device with `wgpu-hal` is not
  safely viable and asks whether Rune should depend on upstream `wgpu` at all; the reply leans to
  staying strictly wgpu-free and using the `NativeSurface` boundary. A comment also points out
  that Slint maintains parallel wgpu versions via feature gates, but no Rune plan to do so is
  recorded.
- **#8958 (open, Windows CPU-only sizing):** human maintainer response confirms the preferred
  shape for backend selection is additive default-on backend features (mirroring
  `metal-backend`, with `cpu-boot` independent) and explicit CPU fallback for GPU-less windows.
  This reinforces that the project is moving toward smaller optional direct backends plus
  `CpuPainter` fallback, not toward adding/restoring a GLES stack.
- **#6743 (closed, 32-bit ARM Android):** triage found no architectural blockers for
  `armv7-linux-androideabi` in Rune itself, but the supported platform docs/CI cover macOS,
  Windows, Linux, iOS, Android and web only. A GitHub search for **Tizen** across Rune issues
  returned zero results; Tizen and GLES-only Linux TVs are not on upstream's platform matrix.

**Direction read:** upstream has deliberately committed to zero-vendored, first-party direct
backends (Metal/DX12/Vulkan/WebGPU/Noop), `CpuPainter` as the GPU-less fallback, and small binary
footprints. A GLES/EGL backend or a reintroduced wgpu stack would work against that direction and
is currently only an open design question (#9357), not a planned feature. The issue thread's own
lean is CPU rendering for GL-only Linux hosts.

## Can a new direct backend run on Tizen? (TV check 2026-12-18)

Checked the S90C/Tizen 9.0.0 filesystem while the TV was powered on (signed-probe executables
cannot run from `/tmp` under Tizen UEP, so this is a library/ICD inventory):

- **Vulkan loader is present, but there is no Vulkan driver/ICD.** `/usr/lib/libvulkan.so.1.3.268`
  and `/usr/local/etc/vulkan/implicit_layer.d/VkLayer_window_system_integration.json` (Wayland WSI
  layer) exist, but `/etc/vulkan/icd.d`, `/usr/share/vulkan/icd.d` and
  `/usr/local/etc/vulkan/icd.d` are empty, no `*icd*.json` exists, and `/usr/lib/driver` contains
  only the Mali `libmali.so` EGL/GLES driver (no `vk_*` symbols). The loader runs but cannot
  enumerate a Vulkan physical device on this TV as shipped. If Samsung/Tizen later exposes a Mali
  Vulkan ICD, upstream's direct Vulkan backend would become the clean way to rejoin upstream.
- **Other new backends do not apply:** direct Metal is Apple-only, direct DX12 is Windows-only,
  direct WebGPU is `wasm32`-browser only, and direct Noop draws nothing (it is the GPU-free test /
  CPU-fallback companion).
- **`CpuPainter` is the only new path that could technically draw on a GLES-only Linux/Tizen
  surface, but it is not a 60 fps TV renderer:** it would need a CPU shared-memory presentation
  path wired into the Evas Wayland surface, and software rasterization of 1080p UI + scroll at
  our instance count is far over the 16.7 ms budget on the TV's ARM cores (and upstream's own
  1280×800 CPU-painter measurements are 54–172 ms on a desktop Xeon). Treat it as an emergency
  fallback, not a Tizen renderer.
- **Conclusion:** no upstream new backend currently covers Tizen; a direct first-party GLES/EGL
  backend (or staying on the fork's wgpu-GLES stack) is required. The Vulkan loader/WSI layer is
  an interesting forward path to monitor if a TV-side Vulkan ICD appears.

**Implication for Runefin:** assume the Tizen target needs a **permanent fork** (or a separately
maintained first-party GLES backend) rather than a temporary patch that will land upstream. Keep
`clean/2026-12-17` / `runefin/player` as the Tizen baseline; treat further upstream upgrades as a
porting project, and watch #9357 / any new GLES PR before investing in a direct-GLES port. If we
do build one, it should be scoped as an upstreamable first-party `rune-gpu` backend + GLSL/ESSL
descendant in `rune-wgsl` (or as a separate Tizen branch) rather than further growing the old
wgpu-hal patch stack.

## Options / next decision

1. **Pin at the c7fd upgrade for now** (current state; likely the permanent Tizen fork path).
   Keep Tizen on GLES with the existing fork patch; treat the 1,057 newer upstream commits as
   unavailable until a GLES decision is made. Selective backports need to be checked case by
   case and can conflict with the old renderer split.
2. **Port Tizen to a direct GLES backend in upstream's new `rune-gpu`** (recommended if Tizen is
   to stay on current Rune). Scope: libEGL/libGLES2-3 FFI loaded at runtime, Wayland/EGL surface
   creation and transparent composite alpha, a GLES implementation of the new backend facade,
   GLSL ES 3.0 emission/precompilation for Rune's built-in shader archives (upstream retired
   `naga`), and preserving the fast pinned image/rect paths (or their new equivalents). This is a
   substantial standalone project and should be prototyped before merging more upstream commits.
3. **Ask/upstream a GLES backend** if the direct-backend abstraction is intended to support
   GLES hosts; otherwise maintain option 2 as the fork's main divergence.
4. **Keep latest Rune for desktop/web only** is not a clean single-repo answer because Runefin
   has one `rune` dependency; splitting branches/builds would multiply maintenance. Revisit only
   if Tizen stops being a target or hardware gains a working Vulkan path.

## Next steps

1. Keep the new pin at `ec2f6e8d31` (upstream `c7fd356877`) verified through `scripts/check.sh`,
   snapshots and wasm check; push the fork's `clean/2026-12-17` branch and point
   `origin/runefin/player` at the tested commit if it is not already fast-forwarded.
2. Decide on direct-GLES backend vs. staying pinned; if porting, start with a spike for EGL on
   the S90C (surface alpha + shader archive) before touching Runefin's app code.
3. Continue the Tizen frame-budget work from `docs/research/39-tizen-native-frame-profile-2026-12-17.md`
   on the upgraded pin: replace/cheapen `t_soft_scrim` gradients, fix `ImageFast`'s GLES fallback,
   profile `runtime` and `EmbedDamage::prepare`, and check the new upstream text/renderer fixes
   do not regress the TV.

## Resolution — direct GLES backend (2026-12-18)

Upstream `fe288ae75d` is merged into the fork as `3b2486b347` on `clean/2026-12-18`
(1,064 commits after `c7fd356877`), with a new first-party EGL/GLES backend instead of the
retired wgpu stack. Follow-up `6007bf66d9` makes `rune/test-support` forward
`rune-runtime/test-helpers` for downstream tests. Runefin pins
`5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1` (latest P0–P6 optimization commit; `6007bf66d9` was the migration pin), drops the old `[patch.crates-io]` lines, and
enables the new upstream gates on its Rune dependency: `uber-shaders`, `layer-effects`,
`partial-damage`, `retained-paint`, `desktop-shell`, `animated`, `svg-raster`, `text-edit`,
`virtual-list`, plus `rune/gles` on the Tizen feature. Runefin's tests also need a
`rune/test-support` dev-dependency (and `focused_key`/accessibility JSON types adapted to the
new upstream API).

- **Backend location/design.** `crates/rune-gpu/src/gles/{mod,egl,resources,shader,command}.rs`,
  selected by `rune-gpu/gles-tizen` (`glow 0.17`, `khronos-egl 6.0.0` dynamic, `naga 30.0.2`
  `wgsl-in`/`glsl-out`), exposed to apps as `rune/gles`. The old fork behaviour is preserved:
  raw Wayland display handle registration, EGL window config selection on
  `eglGetDisplay(wl_display)`, transparent alpha configs when advertised, GLES 3.0+ only,
  `RUNE_GL_SRGB_IMAGE_FAST` and `RUNE_GL_HOT_PIPELINES` render gates, HDR/media patches and the
  generated SPIR-V archives.
- **How it maps WebGPU.** WGSL is translated through Naga GLSL ES 300/310/320 with
  `ADJUST_COORDINATE_SPACE`; pipeline constants/overrides are processed before emission;
  bindings/samplers are remapped post-link. Buffers/textures are zero-initialized; render
  passes use temporary FBOs; partial mip views are copied to transient complete textures;
  sRGB/linear `view_formats` are aliased for sampling and render targets (with copy-back on
  pass end); the swapchain renders to an internal texture/FBO and presents via a Y-flipped
  blit; command buffers execute synchronously under a per-device GL context lock. Compute
  pipelines and external texture bindings are intentional stubs (Tizen's player uses AVPlay's
  plane behind a transparent hole).
- **Host verification.** `cargo check -p rune --all-targets --features gles` passes;
  `cargo test -p rune-gpu --features gles-tizen --test gles_backend` passes 3/3;
  `cargo test -p rune --lib --features gles render::` passes 989 with 14 failures on this host.
  Those remaining failures reproduce in the default Vulkan backend or are known stale/baseline
  issues (atlas/prefix reset tests, compact-glyph 1-LSB parity, IGPU layer-spare policy,
  encoder lifecycle children, precompiled metallib freshness, device-limit tests; one parallel
  image-upload test passes alone). No GLES-specific failures remain.
- **Runefin verification.** `scripts/check.sh` passes (guardrails, format, clippy `-D warnings`,
  `jellyfin-api` 54, `seerr-api` 25, `runefin` 521 passed/27 ignored, `runefin-tizen` 3,
  release build); `scripts/snapshots.sh` regenerates the 14 core PNGs with small upstream-merge
  differences (≤4/255 channel); `cargo check -p runefin-web --target wasm32-unknown-unknown`
  passes; the armv7 TPK builds and installs/launches on the S90C with no errors and D-pad input
  drawing frames (~17.8 ms mean over a 12-frame sample; AVPlay/full perf re-measurement still
  pending).
- **Stale precompiled media artifacts.** Fork-modified `video.wgsl` has not been recompiled
  into `crates/rune-media-surface/shaders/dxbc/video.*.dxbc` + `dxbc_hash.rs`/`dxbc_table.rs`
  or the Metal `video_native*.metallib` + `metal_table.rs`; regeneration needs Windows FXC /
  macOS Metal. This is the known `dxbc_archive_tests`/metallib freshness caveat and does not
  affect Tizen AVPlay playback.
- **Next pass.** The direct backend's ordered optimization plan is
  `docs/plans/2026-12-18-gles-backend-optimization.md` (re-baseline measurement first, then GL
  state/allocation/FBO caching, presentation, uploads, shader caches, renderer fast paths, CPU
  runtime and visual polish).

- **Optimization pass (2026-12-18, P0–P6) and follow-up.** Fork commits through
  `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1` add the backend profiling counters, state/FBO/
  alias caching, lazy texture zero-init, chunked worker uploads with yields, Naga module reuse
  and disk `glProgramBinary` caching, embedded frame phase timing, and the Tizen flat soft-scrim
  / GLES ImageFast shader transform. Runefin pins that rev. P7 visual detail polish, the native
  playback profile (409 DirectPlay / 5 Transcode across 414 films) and AVPlay seek coalescing
  then landed app-side; TV verification and remaining budget gaps are recorded in
  `docs/plans/2026-12-18-gles-backend-optimization.md` and
  `docs/research/41-tizen-native-learnings-2026-12-19.md`.
