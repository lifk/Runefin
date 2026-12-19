# Tizen native frame profile — 2026-12-17

> **Follow-up (2026-12-19):** the direct EGL/GLES backend, P0–P7 optimization, native playback
> profile and AVPlay scrub have since landed (`docs/research/40-rune-upgrade-and-divergence-2026-12-17.md`
> Resolution, `docs/design-tizen-native.md` §11,
> `docs/plans/2026-12-18-gles-backend-optimization.md` and
> `docs/research/41-tizen-native-learnings-2026-12-19.md`; final Runefin pin
> `5a4b1cec0dd6d9b3f3b02fe3553da4f3b0235ca1`). The measurements below were taken on the prior
> instrumented embedded-host build before that migration; treat them as diagnostic evidence, not
> current numbers, and see the final results in the plan and design doc before tuning again.

Follow-up to `docs/research/37-tizen-native-phase0-2026-12-13.md` and the Tizen sections of
`docs/design-tizen-native.md` §4.5. The S90C is still the target (`armv7l`, 1920×1080, 60 Hz,
GLES surface, `srgb_blend = true`).

## Method

Temporary profiling in the fork split one embedded `LayerHost` frame into `acquire`, `runtime`
(`commit`/`layout`/`paint`/`motion`), `prepare_draw` (`EmbedDamage::prepare` + image upload),
`prepare_ui`, `draw` encode, `submit`, and `present`, with draw-call/render-pass counts and an
`srgb`/surface-size check. A temporary `view` hook recorded `route`, `in_app`, loading and focus
changes so log lines can be tied to a screen. All instrumentation was removed before finishing;
the useful lesson is that embedded `LayerHost` does not invoke `App::on_frame_encoded` or
`App::on_frame_stage`, so normal Rune observability hooks do not see these frames.

Measurements below are wall-clock on the TV from the temporary release arm build. They are
diagnostic numbers, not a benchmark harness.

## What the numbers showed

- **Static/startup frames are inexpensive.** First steady frames measured `runtime` ~8–10 ms,
  `prepare_draw` ~0.3–0.8 ms, `prepare_ui` ~0.07 ms, encode ~0.1 ms, `submit` ~1 ms, and
  `present` ~4–6 ms.
- **Scrolling/focus frames are dominated by `present`.** Home/detail frames with 49–60 draw
  calls and 3–4 passes measured `present` ~40–80 ms (spikes to ~100 ms), while `runtime` was
  ~17–25 ms, `prepare_draw` ~5–15 ms (spikes 26/58/82 ms), `submit` ~2–4 ms, `prepare_ui`
  ~1–2 ms, and encode ~0.5–1 ms.
- **Detail loading can add many passes.** Initial detail frames showed 10–14 render passes and
  occasional 70 ms `runtime` frames; steady scroll frames usually had 3–4 passes.
- **The number of draw calls tracks `present` closely.** Removing the two-stop Tizen
  `t_soft_scrim` gradients as an experiment collapsed draws from ~49–60 to ~7–9 and dropped
  `present` to ~10–17 ms, `runtime` to ~3–8 ms, and `prepare_draw` to ~0.3–0.8 ms. Caveat: this
experiment was run before the route logger was exercised on the TV, so the exact screen/state
  of every frame still needs confirmation with the route hook before treating the magnitude as
  final. The draw-count and `present` direction matches the gradient/general-shader hypothesis.
- **Why gradients are expensive on GLES.** The general uber shader handles gradient rects
  (`Kind::Rect` with gradient variants); the hot pinned set only covers `ImageFast`, `RectOpaque`
  and `RectFast`. A gradient inserted between pinned primitives also splits run batching, adding
  draw calls/pipeline switches (on the order of ~1 ms per draw in the observed frames). The
  gradient fragment shader itself is much larger than the pinned fast paths.
- **`ImageFast` still took the four-tap sRGB path on GLES.** `ImageFast` only takes its
  single-tap plain-alias path when `g.pad.x > 0.5`; GLES has no sRGB texture-view alias, so it
  falls into the four-tap `image_texel_srgb` path. A temporary runtime transform for
  `image_fast.wgsl` (sample `images` once, encode once for opaque images when `g.pad.y > 0.5`)
  was prototyped alongside the existing `RUNE_GL_SRGB_IMAGE_FAST` transform; alone it was a
  smaller win than removing gradients and has not been kept in the tree yet.
- **CPU cost is also above budget.** Even ignoring `present`, `runtime` ~17–25 ms is over the
  16.7 ms frame budget on the scrolling screens, and `prepare_draw` (damage planning) alone can
  cost ~5–15 ms. The coarse profile does not say which runtime phase dominates; the embed host
  does not emit Rune's per-frame stage callbacks, so a throwaway phase probe or upstream embed
  observability support is needed next.

## Learnings

1. Reducing **draw count / pipeline switches** matters as much as shader math on this GLES
   stack. Keeping scrolling frames on the pinned fast paths is the first-order lever.
2. Do not keep visual scrims on the general uber shader on Tizen while tuning the frame budget.
   Either use flat fills or build a dedicated small linear-gradient path that stays in the
   pinned run structure (and check that it looks good on the TV).
3. The earlier “remaining cost is full-screen fill” conclusion is too narrow: `present` is
   still the largest single bucket, but the frame also pays for gradient shader work, extra
   passes and draw splitting, plus CPU runtime and damage planning.
4. Partial-damage planning (`prepare_draw`) is expensive on these scrolling frames; with the
   GPU already redrawing most of the screen, check whether damage planning is earning its cost
   on GLES or can be bypassed/simplified for full-frame animation.
5. Keep the Tizen theme wrapper approach (`TvPaint`) consistent: desktop/web keep Rune's exact
   effects; only TV-specific paint policy changes behind `cfg(feature = "tizen")`.
6. Embedded `LayerHost` observability is a gap: add a small host stats path or wire
   `on_frame_encoded`/stages for embedders before relying on phase attributes again.

## Next steps

1. Rebuild/install from the committed clean tree and re-measure with route logging on a known
   detail-scroll sequence (the temporary no-op `t_soft_scrim` experiment should not be kept as
   is: it removes visual scrims).
2. Replace gradient scrims on Tizen with either tuned flat fills or a small pinned linear
   gradient shader/pipeline that does not split pinned runs; compare screenshots and
   frame timings for Home, detail and cards.
3. Re-test `ImageFast` on GLES with the `image_fast.wgsl` single-tap transform; if it still
   helps after gradients are fixed, upstream it as a fork commit alongside the existing
   `RUNE_GL_SRGB_IMAGE_FAST` work, and check whether a raw-sRGB/plain path can avoid the
   per-pixel encode.
4. Profile `runtime` phases on detail scroll (view/layout/paint/motion/commit) and
   `EmbedDamage::prepare`; avoid expensive full-frame damage planning when the frame is not
   partial, and look for retained paint-keep wins.
5. Inspect why detail loading reaches 10–14 passes (layers, scroll fades, guarded blur, transient
   overlays) and keep steady scrolling at 1–2 passes where possible.
6. Run `scripts/check.sh`, wasm check and `scripts/snapshots.sh`; commit any Rune fork changes
   as a standalone pin bump with core-view diffs, and document final TV measurements here and
   in `docs/design-tizen-native.md`.
