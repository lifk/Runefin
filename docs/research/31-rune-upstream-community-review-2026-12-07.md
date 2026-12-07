# Rune upstream and community review — 2026-12-07

The Rune pin moves from `c8dacb13` (the 2026-11-30 head) to `472439cf9`: the merge of
`upstream/dev` `ed2252038` (794 commits, 512 new changelog fragments) plus four fork commits that
keep a downstream build possible after upstream moved more of its vendored crates behind features
(§1). This pass also reads the community's week for interaction, accessibility, text and media
lessons, and checks the one shipping Rune app we follow.

Method: `git fetch upstream` in the fork, `git diff`/`git log` of `45e23755..upstream/dev`, the
changelog fragments the range adds, the contributor branches, and the fetched
`anomalyco/opencode-rune` tree at `9e4d8ea` (`--depth 1`; file contents verified, history is
not).

---

## 1. The merge

- **794 commits, 14 conflicted files** (no modify/delete this time). Upstream spent the week on
  the text pipeline, X11/Wayland edges and performance rather than another module split:

  | Area | Upstream change | Fork resolution |
  |---|---|---|
  | `TxCold` | replaced by the `tx_cold_fields!` table with `extend`/`or`/`later`/`replace` categories | the HDR request is a `later` field beside `srgb_blend` |
  | uber/LCD pipelines | a per-device cache keyed by `UberKey`/`LcdPipelineKey` | the keys carry `hdr`; precompiled flags are off for `Rgba16Float` |
  | video colour | `ColorGamut` (Display P3) bit in `color.y` | shared bitmask: 1 BT.709, 2 P3, 4 BT.2020; PQ/HLG stay in `color.z` |
  | `FrameHost` | impl moved to `window/host/draw/frame.rs` | `needs_reblend` there compares the recorded HDR request |
  | text fallback | upstream now has `is_math_alphanumeric` | the fork's fallback patch is dropped |
  | shaping | calls `parley_engine::with_byte_order_ltr` / `with_no_wrap_analysis` | `parley-patches` feature; stock parley path when off |
  | winit | more vendored extras: lock/level-3 modifiers, X11 sync acks | the same `wayland-csd-corners` gate, now on by default |

- **Done at the feature layer this week.** Upstream split what used to be unconditional winit
  dependencies into default features: `x11`, `wayland-csd-frame` (titleless Adwaita frames),
  `audio-decode`, `jspi`, `web-video`. A `default-features = false` app silently lost X11 and
  client-side frames; the app's rune features now name `x11` and `wayland-csd-frame`, restoring
  the pre-split behaviour.
- **A second downstream hazard: the vendored parley.** Upstream's new shaping calls exist only in
  `vendor/parley_engine`; a consumer that resolves crates.io `parley_engine` fails to compile.
  `rune`'s default now enables `parley-patches`, and `default-features = false` takes the stock
  path. This is the same shape as the winit gate and is documented in the fork's `Cargo.toml`.
- The fork's delta is now **56 files, +836/−82** outside the vendored crates. Upstream adopted
  two of our three text patches, so the delta stays flat despite the extra gates.

**Supersessions.**

| Ours | Upstream | Decision |
|---|---|---|
| `rune-text` symbol fallback | `is_math_alphanumeric` in `fonts/fallback.rs` and `script_fonts.rs` | drop the fork patch |
| `VideoInfo` colour matrix/transfer floats | `ColorGamut` bit + matrix enum | adopt; the app maps SMPTE EG 432 to DisplayP3 |
| process-wide return activation | `Cx::press_on_return` | already adopted last pass |

---

## 2. What the community changed, by design pattern

### 2.1 Focus and pointer: fewer automatic decisions

- **`Cx::keyboard_focus_only()`** (2026-12-05) stops pointer presses from focusing controls; text
  fields and `El::focus_on_press()` controls still take focus. Tab, modal focus and `Tx::focus`
  are unchanged.
- **`Cx::no_focus_rescue()`** (2026-12-05) ends focus when the focused control leaves or can no
  longer hold it, instead of moving focus to a surviving neighbour.
- **Modal focus return** drops focus when the restore target is gone, rather than letting an
  exiting field's `focus_fallback` land on a control behind the modal (2026-12-03).
- `Dialog::preserve_focus_on_body_press` (rune-kit, 2026-12-05) keeps a focused field when the
  user presses empty dialog space, via a `live_only` hit shield.

**Lesson.** Runefin's TV ring deliberately does the opposite of `no_focus_rescue`: a removed card
hands focus to its neighbour, which is what a rail needs. The two Cx switches are per-window, so
the desk layout could adopt `keyboard_focus_only` later without touching the TV one.

### 2.2 Accessibility: incremental work, not a bigger tree

- A lazy per-pass `KeyIndex` replaces O(N²) ancestor scans for `labelled_by`/`controlled`/
  `active_descendant`; sticky elements keep the `scrolled_only` incremental path (2026-12-05).
- AccessKit updates during scroll/drag are paced at 80 ms (12.5 Hz) and flush immediately on
  activation, announcements, commits, focus/caret changes and motion settle.
- `SortableList` forwards selection to `focus_selected` on list items, so `selected` is exposed
  (2026-12-07).

**Lesson.** The 80 ms pacing is why a screen reader no longer keeps up with a 10-foot scroll at the
cost of input latency; Runefin gets it for free at the pin.

### 2.3 Text: honest ranges and calmer fields

- **`El::conceal(ranges)` / `TextEdit::set_concealed`** (2026-12-02) hides byte ranges from
  shaping, caret stops, hit-testing and AccessKit while the model keeps the full text for copy,
  undo and IME. Suitable for secrets and folded regions.
- `Tx::text_focused()` now reports an editable field's focus in **every** handler, not only
  `on_key_capture` (2026-12-05).
- rune-kit fields gained `.max_len`, `.autofocus`, `.leading(El)` and a labelled clear button
  (2026-12-04).

**Lesson.** `Tx::text_focused()` replaces Runefin's hand-kept `is_text_field` key list in
`tv_input`; the list is already a maintenance liability (thirteen keys, each new field a chance
to break the D-pad).

### 2.4 Media: P3 end-to-end and synchronous probes

- **Display P3 video** (2026-12-05): `ColorInfo::gamut` (default `Srgb`), thumbnails carry a gamut,
  macOS preserves P3 from `AVAssetImageGenerator` and `CVPixelBuffer`, and `video.wgsl` converts
  linear P3 to sRGB when the window is SDR. This is the change that put `gamut` in the app's two
  `ColorInfo` literals; Runefin now maps SMPTE EG 432 (P3-D65) sources to `DisplayP3`.
- **`MediaInfo::probe()`** (2026-12-05) reads duration, frame duration, natural size, sound and
  gamut without creating a player; macOS uses `AVURLAsset`, Windows Media Foundation.
- Audio: `AudioClip`/`AudioClipPlayer` add sample-accurate gapless looping over `AudioOutput`;
  `AudioInputDevice`/`AudioInputStream` add microphone capture with meters (2026-12-02/05).

**Lesson.** Runefin's metadata comes from Jellyfin and its audio path is its own; neither the probe
nor the audio API replaces anything today. The P3 lane is the one that landed.

### 2.5 Performance: measurable primitives, bounded retention

- **Live primitives** (2026-12-05): `procwatch` grows RSS/HWM counters and allocation-free traffic
  counters; every window reports `FrameObservation`, cache counts and `input_to_frame`; a new
  optional `rune-perf-monitor` crate keeps a `WindowMonitor`/`ProcessHistory`.
- **Retention** (2026-12-06): `MemoCache` keeps cold memos across up to 32 unmounted commits
  (512 entries, LRU), evicts pixel/native-surface/secure entries at once, parks detached virtual
  tables in a bounded LRU (16 tables, 65k keys), and skips unchanged known-height scans.
- **Scroll** (2026-12-05): `El::on_scroll_tail_gap` reports `end - offset > margin` without
  clamping the margin to the viewport; `Tx::drag_repeat_next_frame` and `Tx::recheck_held_drag`
  replace hidden probes for held drags.

**Lesson.** The app's `U3` perf audit can use the monitor crate instead of ad-hoc timing, and the
library's `on_far_from_bottom(600.0, …)` "load more" trigger is exactly what `on_scroll_tail_gap`
makes precise.

### 2.6 Platform edges

- `wayland-csd-frame` became its own default-on feature (2026-12-06), so custom-chrome builds can
  omit the `sctk-adwaita`/`tiny-skia` stack; `wayland-csd-title` implies it.
- Wayland `after_presented` retries once after a discard; the exit proxy is dropped cleanly; the
  X11 resize-sync counter is acknowledged after a present; XIM drains before key filtering.
- `Cx::system_text_scale`/contrast/transparency from the previous pass keep spreading to Android
  and the web mirror.

**Lesson.** The app's `x11`/`wayland-csd-frame` features are the whole platform story this week;
desktop mode on the Steam Machine stays stock Plasma, so none of the GNOME-frame work matters
there.

---

## 3. The community app: `anomalyco/opencode-rune` at `9e4d8ea`

The shipping app moved to Rune `08c30955`, a commit **ahead of our merge tip** (upstream added two
more commits before this review was written). Its manifest is the useful part: it builds with
`default-features = false` and an explicit feature list — `accessibility`, `dbus`, `hunspell`,
`metal-backend`, `svg`, `x11` — which is the same path the fork's new gates describe. It draws its
own chrome, so it does not enable `wayland-csd-frame`; it does enable `x11` explicitly, confirming
that dropping X11 by default would have been a real regression.

No new architectural shift since the last review: the lanes (`plugins`/`features`/`crates`/`apps`),
the "no tests" policy and the guardrail scripts are unchanged. The one pattern worth repeating:
their feature list names exactly what the app needs, which is how a `default-features = false`
consumer stays buildable while upstream moves dependencies behind defaults.

---

## 4. Mapped to Runefin

| Area | Pattern | Where it lands |
|---|---|---|
| TV input | `Tx::text_focused()` | `tv_input::is_text_field` becomes a runtime question, not a key list |
| Library "load more" | `El::on_scroll_tail_gap` | `library.rs`'s `on_far_from_bottom`, without the viewport-height clamp |
| Perf audit (U3) | `procwatch` live counters, `FrameObservation`, `rune-perf-monitor` | replace ad-hoc timing with a measured frame/RSS history |
| Navigation cost | bounded cold memo/virtual retention | free at the pin; no app change |
| Password field | `El::conceal` | not needed: the form's `secure` flag already masks |
| Downloads/scroll | `Tx::recheck_held_drag`, `drag_repeat_next_frame` | if the queue grows drag reordering |
| A11y pacing | 80 ms AccessKit turns | free at the pin |
| Video | `ColorInfo::gamut` | adopted: SMPTE EG 432 → DisplayP3 |

**Not adopted now.** `Cx::keyboard_focus_only`/`no_focus_rescue` (the TV ring wants rescue),
`AudioClip`/`AudioInput`, `MediaInfo::probe` (Jellyfin supplies metadata), rune-kit dialogs and
sortable lists.

---

## 5. Verification

- Fork: `cargo check -p rune --all-targets` clean with default features and with
  `--features wayland-csd-corners`; the lib suite is **7379 passed, 1 failed, 17 ignored**. The one
  failure is the known macOS artifact: the fork's HDR `rune-media/video.wgsl` hash is missing from
  the Metal builtin table, regenerable only by `scripts/precompile-metal-shaders.sh` on a Mac.
  Upstream also fixed last week's baseline virtual-selection failure.
- Pin: `crates/runefin/Cargo.toml` and the workspace `[patch.crates-io] accesskit_atspi_common`
  both at `472439cf9`; the app's rune features are `embedded-fonts`, `svg`, `dbus`,
  `accessibility`, `x11`, `wayland-csd-frame`.
- Runefin at the pin: `scripts/check.sh` green (**512 app tests, 27 ignored**, clippy, guardrails,
  release build). The only app source change is the `gamut` lane in the two `ColorInfo`
  literals.
- `scripts/snapshots.sh`: 12 views differ; 11 only by one level on at most 0.03 % of pixels
  (text-stack rounding) and `rail-focus-big`'s glow by up to 70 on 0.22 %. No block moved, and a
  second run reproduces every byte.
