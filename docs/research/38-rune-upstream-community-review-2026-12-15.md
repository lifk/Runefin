# Rune upstream and community review — 2026-12-15

The Rune pin moves from `f9aa9b0a4` (the 2026-12-07 web/parley head Runefin carried) to
`9dc03a67e`: the merge of `upstream/dev` `b6160a39e` (2,241 commits, 1,384 new changelog
fragments) into the Runefin fork, plus follow-ups dropping a stale text test (`bc6b11f6e`) and
widening rune-media's dmabuf metadata for 32-bit Linux (`9dc03a67e`, found by the Tizen armv7
cross-check). The merge
took 44 conflicted paths across the native-surface rewrite, the renderer move into
`rune-render`, the first-party text stack, and the window-host refactor. This pass also reads
the community's week for interaction, web and performance patterns, and checks the shipping
Rune app we follow.

Method: `git fetch upstream` in the fork, `git diff`/`git log` of
`ed2252038..upstream/dev`, the 1,384 added changelog fragments, the contributor branches, and a
fresh `anomalyco/opencode-rune` clone at `d81fc4ced` (compared with `9e4d8eaf` from the
2026-12-07 review).

---

## 1. The merge

- **2,241 commits and 44 conflicted files.** Upstream spent the week on the window stack, the
  renderer/GPU split, a first-party text stack, accessibility and a large wasm/web feature split
  rather than one isolated refactor:

  | Area | Upstream change | Fork resolution |
  |---|---|---|
  | windowing | first-party `rune-window` with native Linux Wayland/X11, macOS AppKit, Win32 and wasm web backends replaces winit on all six targets | dropped the `wayland-csd-corners` feature and every vendored-winit gate; Runefin keeps `x11` and `wayland-csd-frame`; design-height scaling and injected-key plumbing follow the new host modules |
  | rendering | `rune-render` owns `RendererCore`; `rune-gpu` wraps wgpu and adds opt-in direct DX12/Vulkan/WebGPU backends plus offline SPIR-V archives | ported the HDR scRGB path into `rune-render` (`UberKey::hdr`, `uber_wgsl::hdr`, upload projection scale, LCD path; pinned fast paths stay off for `Rgba16Float`), and into the new native-surface uniform/output-scale contract |
  | native video | `ColorInfo` already carries BT.2020, PQ and HLG, with BT.2390 EETF tone mapping and EDR headroom; the pipeline gained crop, timing pools and a larger uniform block | adopted upstream's colour/tone-map path; kept the fork's absolute-HDR window mode, isolated-layer scale override and `SurfaceRenderer::set_output_scale`; refreshed `video_vulkan.spv` with `scripts/precompile-spv-shaders.sh` |
  | text | first-party Stage-1/Stage-2 engine and 0-ULP parity suite, first-party FontBlob/collection/locale/fontconfig, split `embedded-sans`/`embedded-mono`, retired `tiny-skia-path` | kept `parley-patches` gates in `platform_face.rs`, `web_fallback.rs` and `segmenter/web.rs`; dropped the now-obsolete covered-symbol math-fallback regression test |
  | accessibility | owned `rune-a11y` with native macOS, Linux AT-SPI2 and Android TalkBack bridges; retired vendored `accesskit_macos`, `accesskit_unix` and `accesskit_atspi_common` | removed the old `accesskit_atspi_common` patch from Runefin; Runefin's patch block now mirrors Rune's five entries (`wgpu`, `wgpu-hal`, `naga`, `winit`, `parley_engine`) |
  | build/deps | GLES deferred-link hooks and other helpers live behind the vendored `wgpu-hal`; Runefin builds against stock crates.io deps when `default-features = false`; debug builds now require `devtools`/`tooling` to parse `--snap`, and `png` gates Rune's compressed PNG writer | added the `vendored-wgpu-hal` fork feature; enabled `png` and `tooling` on native; the wasm path Runefin builds (without `vendored-wgpu-hal`) keeps the synchronous GLES fallback |
  | API | `El::on_press_tx` retired into `El::on_press`/`IntoPressHandler`; `NativeSurface` now requires the `media` feature; `embedded-fonts` split | migrated Runefin's three `on_press_tx` callsites to `on_press`; enabled `media` explicitly on native; the wasm feature list carries `web-browser` and the media/JS features it needs |

- **Done at the feature layer.** Upstream's root `Cargo.toml` now patches five crates
  (`wgpu`, `wgpu-hal`, `naga`, `winit`, `parley_engine`). Runefin's `[patch.crates-io]` was
  updated to the same list at the same fork rev, and `scripts/guardrails.sh` now checks that
  every Rune git line across the root manifest, native crate and web crate names one rev. Cargo
  prints an unused-patch warning for `winit` on Linux because no resolved crate uses it there;
  the entry stays aligned with Rune's root manifest for consumers. The native feature list now
  carries `media`, `png` and `tooling`; the wasm list adds `web-browser`.
- **Fork delta after the merge is 80 files, +810/−105** outside vendored crates (compared with
  56 files, +836/−82 before this pass): most of the old window/winit and video-colour delta was
  superseded by upstream, while the HDR renderer/port and the parley/vendored-GPU gates moved to
  new files.

**Supersessions adopted.**

| Ours | Upstream | Decision |
|---|---|---|
| `wayland-csd-corners` gates on vendored winit extras | first-party `rune-window` native backends | remove the feature and gates; Wayland corners/WM state are now native |
| fork `ColorInfo` BT.2020/PQ/HLG additions | upstream types plus BT.2390 EETF, EDR headroom and crop | adopt upstream colour pipeline; keep only scRGB output scale/absolute-HDR |
| `accesskit_atspi_common` downstream patch | owned `rune-a11y` crates and native AT-SPI2 bridge | remove the patch from Runefin |
| covered-symbol math-fallback regression test | first-party text engine/fallback stack | drop the stale test |
| `El::on_press_tx` callsites | unified `IntoPressHandler` `on_press` | migrate the three Runefin callsites |

---

## 2. What upstream changed, by design pattern

### 2.1 Windowing: one native backend per platform

The week's largest change is `rune-window`: a first-party windowing foundation with native
Wayland/X11 (`9402e17ed`), macOS AppKit (`4ce12ae38`), Win32 (`1cea1088f`) and wasm Web
(`0ad281edb`) backends, retiring the vendored winit stack. The compatibility alias
`extern crate rune_window as winit` kept the host modules recognizable, but feature gates on
vendored winit extras no longer make sense.

**Lesson.** Runefin no longer needs a downstream feature to keep Wayland CSD corners or X11
sync-ack behaviour: those paths are part of the native backend now. This also removed a whole
class of downstream-build hazards around the vendored winit patch.

### 2.2 GPU and shader packaging: replace wgpu from the inside

`rune-gpu` gained a layer of its own, with opt-in direct static backends for Windows DX12
(`1b6c28fd9`), Linux/Android Vulkan (`2ed36b7e4`) and wasm WebGPU (`06565be97`), an
offline SPIR-V 1.3 precompiler and archives (`89342131b`), and the migration of `rune-render`
and `rune` off direct wgpu imports (`004a181e4`). The fork's HDR shader was previously a
string rewrite over the one uber source; in the new layout it also has to account for a
separate renderer crate, cache keys and precompiled-shader freshness checks.

**Lesson.** Any custom shader/feature patch now lives one crate lower than before, and the
precompiled SPIR-V archive is checked at build time. Bump work now includes regenerating it
whenever `video.wgsl` changes; the regular `scripts/check.sh` would only catch a stale table
as a warning, so the bump should run `scripts/precompile-spv-shaders.sh` explicitly.

### 2.3 Text and fonts: the first-party stack takes over the hot path

Upstream landed `FontBlob`/collection/locale/mmap/fontconfig (`d1ffd440f`), the first-party
Stage-1/Stage-2 text engine and 0-ULP parity suite (`ebe6b1908`), split `embedded-fonts` into
`embedded-sans`/`embedded-mono` (`43d319411`), retired `vendor/tiny-skia-path`
(`dfe5e2e07`) and continued the paragraph splice/reflow work (28–64-break paste splicing,
retained paragraphs across resize, segmented-ASCII shaping, deferred fill). The remaining
vendored `parley_engine` hooks are now narrow gates rather than the central shaping path.

**Lesson.** Runefin gets the text engine, fallback and size wins at the pin without app edits.
For the web/Tizen budget, splitting embedded sans/mono and using the gated browser text paths
are now real levers if size work resumes.

### 2.4 Accessibility: owned bridges replace the AccessKit vendor patches

The owned `rune-a11y` crate grew native macOS (`5dca124e0`), Linux AT-SPI2 D-Bus
(`05577baf4`) and Android TalkBack (`5cf19e485`) bridges and retired the vendored
`accesskit_macos`, `accesskit_unix` and `accesskit_atspi_common` copies. The app's naming and
key tests still guard the view contract.

**Lesson.** Runefin's controls and the new native AT-SPI2 bridge now come from the fork's
owned crate; the old downstream patch disappears. New `El::on_unmount` hooks (`1f183f54f`)
are a useful place for cleanup that should run when a screen subtree leaves.

### 2.5 Media and colour: HDR/EDR is now a first-class lane

Upstream's `NativeSurface` work already carries BT.2020/PQ/HLG, BT.2390 EETF tone mapping,
EDR headroom and crop, and the Linux `Player` gained zero-copy dmabuf import and a render-GPU
decoder preference (`98afce245`). The fork's job shrank to preserving its scRGB window output
scale and the absolute-HDR window mode over the new pipeline; the upstream pipeline owns colour
conversion and tone mapping for SDR.

**Lesson.** Keep using Jellyfin/GStreamer for playback, but stop duplicating video colour
maths: future HDR video work should build on upstream's `ColorInfo`/EDR lane. A live HDR
display check is still needed to validate the ported scRGB output path.

### 2.6 Web and wasm: explicit features, split chunks and budget work

The web target got `web-browser` as an explicit feature, wasm build split chunks with
stable manifests (`--split`), `SplitSlot`/`retry_if` and manifest-backed idle prefetch
(`72b128db5`), `AppHandle::update_island` targeted updates, and direct-wasm WebGPU behind
`direct-webgpu`; CI checks the web size budget. The wasm32 browser cfg gating phase 2 and
“kept draw reexport” commits continue shrinking the default graph.

**Lesson.** Runefin's Tizen no-JSPI bundle and 19.5 MB raw / 7.2 MB gzip budget directly
benefit from the same levers: keep the browser feature list explicit (`web-browser`,
`embedded-sans` if mono is not needed), adopt split chunks/idle prefetch if cold start needs
another cut, and keep the blocking-XHR fallback as the feature-off path.

### 2.7 Lifecycle, motion and 10-foot UI primitives

This week also added `El::on_unmount` lifecycle hooks, `Tx::focus_next_in`/`focus_previous_in`,
multi-depth nested sticky headers in `virtual_rows`, `El::virtual_fill`, scroll-offset state,
opt-in Space-release activation, press-scale axes, multi-touch events, long-press filtering,
new blend modes and linear masks, motion blur, 2D affine/perspective transforms, and
`El::window_drag_only`.

**Lesson.** These are cheap follow-ups for Runefin's TV/library/OSD surfaces: `on_unmount`
for per-row cleanup, geometric focus helpers for grids, `virtual_fill`/nested sticky headers
for long rails, and release-to-activate where the TV remote currently commits on key-down.

### 2.8 Performance and memory at rest

The range includes 500+ perf/fix commits: asymmetric paragraph reuse and O(dirty) splices,
paint-keep copy/shift reuse, glyph/atlas pooling, image residency and rounded-clip caches,
lower idle memory across drawables/atlases/overscan, `procwatch` OS-version/heap counters, and
lazy hooks for rarely-used subsystems. Runefin inherits these at the pin; its own snapshots and
launch timings are the check that none of the new defaults regressed the TV path.

### 2.9 Feature-split traps for downstream manifests

Two feature changes bit the app side of this bump. With `default-features = false`,
`dev_tooling_enabled` now requires `devtools` in debug (`all(debug_assertions, feature =
"devtools")`), so a debug binary without it ignores `--snap` and opens a normal window; enabling
Rune's `tooling` restores `--snap`/`--tree`/`--script` and matches the desktop app in
`opencode-rune`. Separately, the new `png` feature gates Rune's compressed PNG encoder: without
it the dependency-free stored-block writer turned each 2560×1600 snapshot into 16 MB instead of
~250 KB. Enabling `png` (already in the graph through `image`) restored compressed output.

**Lesson.** Treat Rune's disabled default features as a checklist on every bump: run a
snapshot before trusting `--snap`, and check output size/format, not just exit status.

---

## 3. The community app: `anomalyco/opencode-rune` at `d81fc4ced`

The shipping Rune app moved 1,112 commits since the 2026-12-07 snapshot (`9e4d8eaf`) and
now pins Rune at `d1bc8097` (2026-12-13, six days behind this week's upstream tip). Its
tree keeps the progressive-disclosure four tiers — 29 `features/*` crates, 31 `crates/*`
libraries and 18 built-in `plugins/*` folders — and now documents the working rules in more
detail:

- **Psychoscript JS plugins as a first-class tier** with a typed `contract.json` and
  TypeScript declarations: each plugin is a folder with `plugin.toml`, optional `app.js`
  app half and `init.js` window half; `--plugin-hot` reloads JS in place, and native Rust
  features stay in `features/*` behind object-safe `&mut dyn *Host` boundaries. The native
  hot paths are deliberately moving out of plugin JS: `plugins/perf` was removed in favor of
  the native perf panel and dormant-VM budgeting.
- **Embeddable building blocks:** `session-view` (`TimelineHost` trait, `ViewState`,
  examples and a headless playground), `opencode-code-view` (virtualized code/diff),
  `rune-parts` (native GPU generative UI and diagrams), `terminal` (Ghostty-VT),
  `browser-pane`/out-of-process CEF sidecar, and `rune-drive` for scripted visual capture.
- **Guardrails instead of tests:** the repo still has a hard no-tests policy and verifies by
  building/running and `--snap`/`--tree`/`--script`; `scripts/guardrails.sh` runs 14 cheap
  checks (crate layering, file/folder size, dialog presets, generated tables, plugin props,
  motion/disclosure invariants, net trust, cursor allow-list, private strings). The docs make
  explicit state machines mandatory for modes/phases (`State` enum, `step(State, Event) ->
  Effects`), lock hot struct `size_of` values and memory budgets (<= 200 MB active, ~100 MB
  idle), and require dormant plugin VM sweeps plus bytecode eviction.
- **Web parity:** `apps/web` is a thin wasm32/WebGPU shell depending directly on
  `opencode-desktop` with no duplicated feature crates; the root manifest pins one Rune rev
  for every dependency and patch and says upstream fixes belong in `anomalyco/rune` first.
  Its manifest still carries the `default-features = false` explicit-feature pattern and—at
  its 2026-12-13 pin—the older vendored patch names, a reminder to re-check that list when the
  next upstream window ends.

**Patterns worth taking.** The embeddable `session-view` host-trait seam maps cleanly to
Runefin's planned screen/state splits; the guardrail scripts show how to encode a bus-factor
rule (cursor/motion/text clipping) as a cheap check; the native-perf-panel/dormant-plugin-VM
work confirms that cold hot-path UI belongs in Rust, not in script layers. We are not importing
the plugin runtime, CEF/office sidecars, or the no-tests policy itself.

---

## 4. Mapped to Runefin

| Area | Pattern | Where it lands |
|---|---|---|
| Windowing | native `rune-window` backends | done in this bump: drop `wayland-csd-corners`, keep `x11`/`wayland-csd-frame`; design-height/injected keys follow the new host |
| Build pins | five upstream patches + one-rev guardrail | done: Runefin patches mirror Rune's root list; guardrail checks all Rune git lines; regenerate SPIR-V on `video.wgsl` changes |
| Feature flags | downstream checklist for `default-features = false` | done: native enables `media`, `png`, `tooling`; wasm enables `web-browser`; design.md records the dependency line |
| HDR | upstream BT.2390/EDR colour lane + fork scRGB output scale | done: colour types eliminated, renderer/native-surface port; live HDR display check still needed |
| Text | first-party engine, split embedded fonts | inherited at the pin; split sans/mono in web build if size needs it |
| Web/Tizen | explicit `web-browser` feature, split chunks, idle prefetch | done: wasm feature list names `web-browser`; evaluate `--split` for Tizen cold start |
| TV input & layout | `on_unmount`, `focus_next_in`, nested sticky headers, `virtual_fill` | follow-ups for library/home cleanup and long rails; keep the TV focus ring policy |
| Motion & polish | press-scale axes, long-press filtering, blend/linear masks, motion blur | optional polish for OSD/cards after the bump is green |

**Not adopted now.** Plugin runtime/Psychoscript, CEF browser/office sidecars, `rune-drive`
automation, the no-tests policy, and the community's OS memory allocator choices.

---

## 5. Verification

- Fork: merge `3e48740a7` + follow-ups `bc6b11f6e` and `9dc03a67e` on `clean/2026-12-15`;
  pushed to `origin/runefin/player`. `cargo check -p rune --lib` and `cargo check -p rune --all-targets`
  pass on Linux; focused tests passed: `rune-render` HDR WGSL-variant tests, `rune-media`
  `native_surface::hdr` tests (7/7), and the precompiled SPIR-V generator round-trip reported
  59 shaders / 64 entries all `spirv-val` clean.
- Runefin at the pin: `9dc03a67ebb8b573bc2c648be92ca26066ecf58f` in the native and web
  `rune` dependencies plus all five root patch entries; `media`, `png` and `tooling` enabled on
  native; `web-browser` enabled for the wasm targets; three `on_press_tx` callsites migrated to
  `on_press`.
- `scripts/check.sh`: guardrails, formatting, clippy with `-D warnings`, both API crates and the
  app suite pass, and the release build finishes. `jellyfin-api` 54 passed (4 live + 1 perf
  ignored), `seerr-api` 25 passed (6 live ignored), `runefin` 517 passed / 27 ignored (up from
  512 / 27 at the previous pin), plus 2 doc tests.
- `cargo check -p runefin-web --target wasm32-unknown-unknown --locked`: passes (existing
  dead-code and experimental-JSPI deprecation warnings only).
- `scripts/snapshots.sh`: all 14 core views render in ~17 s and are compressed PNGs again. 13
  differ from the previous pin; `in-app-osd.png` is byte-identical. `detail.png` changes only
  in glyph antialiasing (max channel delta 5, 2.1 % of pixels); `keyboard-big.png` changes by
  at most 1 on 0.02 % of pixels. The remaining views combine that text rasterization with the
  logo/wordmark image filter change (localized deltas up to 233 on <5.6 % of pixels; mean
  absolute delta ≤0.03/255). No layout moved.
- HDR output was compiled and unit-tested on the fork, but no live HDR display check was run in
  this session; the scRGB path still needs validation on an HDR-capable output.
