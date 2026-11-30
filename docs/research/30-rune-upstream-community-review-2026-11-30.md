# Rune upstream and community review — 2026-11-30

The Rune pin moves from `c2e2eb6c7` (2026-11-25) to `c8dacb13b`: the merge of `upstream/dev`
`45e23755` (532 commits, 2,488 files) plus two fork commits — the vendored-winit feature gate
re-applied at upstream's new call sites, and the global return-activates switch removed once
`Cx::press_on_return` carried the TV opt-in. This pass reads the community's changes for design
and interaction lessons as well as for APIs we can call; the last section maps them onto
Runefin.

Method: `git fetch upstream` in the fork, `git diff`/`git log` of `2b4711e4f..upstream/dev`
(the last merge's upstream tip to this one), the 402 changelog fragments the range adds, the
contributor branches carried on `upstream`, and the fetched `anomalyco/opencode-rune` tree at
`495fbb7` (`--depth 1`; file contents verified, history is not).

---

## 1. The merge

- **532 commits, 20 conflicted files** (14 content conflicts, 6 modify/delete), 4 conflicted
  hunks beyond the restructure. Upstream split `app.rs`, `el/tx.rs`, `runtime/api.rs`,
  `window.rs` and `window/host/{create,events}.rs` into capability modules, so the fork's
  patches were re-homed rather than restored file by file:

  | Fork patch | Upstream home now |
  |---|---|
  | `App::hdr` | `app/options.rs`, beside `srgb_blend` |
  | `AppHandle::key` (injected keys) | `app/handle.rs`, beside `wake` |
  | `Tx::set_hdr` | `el/tx/appearance.rs`; the request is a `TxCold::hdr` |
  | `Runtime::focused_key` | `runtime/input/keys.rs` (public) + `runtime/api/test_support.rs` |
  | `takes_return` opt-in | `runtime/input/focus/query.rs`, beside upstream's new `Cx::press_on_return` |
  | design height / `window_scale` | `window/mod.rs`, used at every host point conversion |
  | HDR surface choice | `window/surface.rs` (`select_surface_format_for`) + `window/hdr.rs` |
  | HDR window setup | `SurfaceParams::hdr` + `apply_hdr_output` in the create, reattach and GPU-loss paths |
  | media HDR uniforms | `native_surface/pipeline/frame.rs` (`output` lane, layer bind) |

- The fork's delta after the merge is **53 files, +789/−63** (was 41 files, +880/−96): upstream
  absorbed the native-surface performance work, the HDR colour maths stayed ours, and the
  window-path patches shrank because most of their host code is now upstream's.
- **The `wayland-csd-corners` feature is still required.** Upstream now calls the vendored winit
  Wayland/X11 extensions unconditionally (`reap_closed_wayland_windows`, `wayland_wm_state`,
  `take_wm_state_changed`, `content_corner_radius`, `has_client_side_frame`,
  `set_wake_on_wayland_read`). The fork's workspace patches crates.io winit to `vendor/winit`, but
  a downstream app resolves crates.io winit; the first Runefin build at the pin failed on exactly
  those eight call sites. The gate is re-applied there, so a build without the feature keeps
  square corners, default WM state and no event-loop wake, and still compiles.
- **HDR survives upstream's `wide_color`.** `App::wide_color(true)` (2026-11-28) is Display P3 on
  macOS: `Rgba16Float` + `ExtendedSrgbLinear` chosen by `select_surface_format`, blending in
  linear light. Our HDR asks for the same format and colour space but for a different reason
  (scRGB output on Linux/Windows), scales SDR white by BT.2408's 203/80 and reports through
  `hdr_status`. The two share the surface branch; `apply_hdr_output` leaves a macOS wide-color
  surface alone when the app did not ask for HDR, so neither path disturbs the other.

**Supersessions adopted.**

| Ours | Upstream | Decision |
|---|---|---|
| global `rune::set_return_activates` | `Cx::press_on_return()` (window-wide) + `El::press_on_return()` | Adopted: the view opts its tree in while `big_screen` is set, and the fork's global was removed (`c8dacb13`). |
| `El::virtual_overdraw` | `El::virtual_overscan(overscan, edge)` | Already adopted in 0.4.2; unchanged. |
| `Tx::set_fullscreen` | `Tx::set_full_screen` | Already adopted; unchanged. |

---

## 2. What the community changed, by design pattern

### 2.1 Focus: geometry, intent, and when a click takes focus

- **`El::directional_focus`** (2026-11-30) gives a container opt-in 2D geometric arrow navigation:
  every child stays a normal Tab stop, and unhandled arrows move to the nearest reachable focusable
  control in that direction, preferring perpendicular-band overlap. Focused text inputs, sliders,
  caret browsing, inner focus groups, comboboxes, overflowing scrollers and `on_key` handlers keep
  their arrows first; edges do not wrap; nested containers, modals and memos scope cleanly.
- **`Cx::press_on_return()`** (2026-11-30) turns "Return presses the focused control" on for the
  whole window without `web_focus`'s click-to-focus and Tab-order changes. It is the supported
  version of the global the TV build has used since 0.3.
- **Touch focus lands on tap-up** (2026-11-27): focus, blur and caret/selection changes defer from
  touch-down to tap-up, so scrolling, pinching, edge swipes and cancelled touches keep a field
  and its soft keyboard open.
- `TextInput::plain` now draws its forced-colors focus outline on `State::Focus`, matching
  `TextArea::plain`; `Tooltip`/`HoverCard` anchored through `anchor_with` use `anchored_fit`.

**Lesson.** Directional focus is what a library grid wants when a row is not a focus group: the
D-pad should reach the geometric neighbour, not the DOM-order one. Runefin's grid is a `virtual_rows`
list of cards; a per-row `directional_focus` region (or one on the grid container) is a smaller
change than hand-written index maths in `tv_focus.rs`, and it keeps Tab behaviour for the desktop.

### 2.2 Accessibility is a surface, not a label

- **`El::a11y_action(id, label, f)`** (2026-11-27) declares custom accessibility actions, published
  as AccessKit `CustomAction`, in `accessibility_json()`/`a11y_json()`, on VoiceOver's Actions
  rotor, on AT-SPI's `Action` interface and as hidden buttons in the web mirror.
- **`El::current(Current)` / `aria-current`** (2026-11-27) marks the current page, step, location,
  date or time for every backend.
- **`"feed"` role**, and ordered-set items (articles in a virtual log/region) now carry their own
  `size_of_set` even when the container is not an ordered set; `aria-posinset`/`aria-setsize` reach
  the web mirror and virtual items (2026-11-27).
- `El::role_description`, a scrollbar role, a tooltip name fallback, `a11y-cell-spans` on a
  contributor branch.

**Lesson.** The rail's current page has no announcement today, and cards expose only their label.
`current` + one or two `a11y_action`s per card ("Play", "Add to queue") are cheap and make the TV
UI usable with a screen reader without rebuilding anything.

### 2.3 Motion: intent, not per-element exceptions

- **`MotionIntent::COMPOSITE`** (2026-11-30) exempts leaves inside a container that holds layers of
  one visual (sharp text over a blurred glow, motion-trail copies) from reporting `ink-overlap`
  against each other, while still checking overlaps with the rest of the screen. It removes the
  per-element suppression Runefin's OSD glow would otherwise need.
- **`Transition::fade_last(fraction)`** (2026-11-30) holds a travelling exit's fade until the end of
  its travel: a sliding pane stays opaque while it leaves its footprint and fades over the final
  sliver. `kit_rules` forces removals to fade to 0 across presence by default.
- **Pinned `stick_bottom` viewports under `El::instant_changes`** (2026-11-29) land slack at once on
  the commit frame instead of gliding; `animated_changes` under an instant root still glides.
- **Reduce Transparency** (2026-11-27): `Cx::system_reduced_transparency()` reads macOS, Windows and
  `prefers-reduced-transparency`, and `El::backdrop_blur` draws only its fill while it is on.
- `RollingText`/`Transition::roll` smooth timeline growth; a glyph reversed mid-entrance continues
  from where it stood (2026-11-28).

**Lesson.** The reduced-motion rule now has a sibling: reduced transparency removes the blur but
keeps the fill. Runefin's ambient washes, rail blur and OSD scrim should follow it rather than
only the Reduce Motion switch.

### 2.4 Virtualization: explicit floors and reuse

- `virtual_overscan(overscan, edge)` no longer keeps a 32-row minimum while pinned to the end of a
  `stick_bottom` viewport (2026-11-28); lists without an explicit overscan keep the old default.
- A kept `region` keeps its `virtual_rows` mounted rows across unrelated commits when the list is
  the region's root, when a non-reusable sibling lives beside it, or when focus/selection rests in
  a mounted row (2026-11-28).
- `El::virtual_rows_gap_zero`, virtual selected rows, and `region` row reuse across commits round
  out the same pass.

**Lesson.** Home's "recently added" sheet and the library grid both live inside kept regions with
siblings (headers, filters); the reuse rule is what keeps a scrolled row mounted when a filter chip
above it changes.

### 2.5 Text, layout reads and typography

- **Scoped layout reads** (2026-11-30): `Cx::layout_in`, `layout_in_with`, `layout_size_in`,
  `window_layout_in*` and matching `memo::*_in` helpers read an element keyed inside a scope, for
  independent subtrees that reuse keys.
- `El::key_ref` (2026-11-30) reads an element's explicit key before it mounts.
- **`Cx::system_text_scale()`** (2026-11-27) reports the OS text-size preference and re-runs the view
  and memos on change; Linux uses the settings portal, Windows `TextScaleFactor`, iOS Dynamic Type,
  web a `10rem` probe.
- **`Cx::system_increased_contrast`** now follows Linux's portal contrast setting and the web
  `prefers-contrast`/`forced-colors` queries (2026-11-27).
- Localized font family names resolve through OpenType name-table aliases; zero letter-spacing
  keeps format controls; Markdown fixes for hard breaks, inline code wrap, quote/rule margins.

**Lesson.** A 10-foot UI on a TV is often scaled and high-contrast by the viewer. Runefin's token
table can read `system_text_scale` and `system_increased_contrast` once per frame and pick a
larger type step or a stronger border, which is far cheaper than a settings screen.

### 2.6 Media: audio, HDR, and the native-surface fast path

- **`AudioOutput`** (2026-11-26): a streaming PCM API backed by a pure state machine, a bounded
  zero-allocation ring buffer (2.5 s default), event delivery through a `WakerSlot`, a silent sink
  for tests/web, and Linux backends that `dlopen` PulseAudio (`libpulse-simple`, so PipeWire via
  `pipewire-pulse`) with an ALSA fallback (2026-11-26). No build-time audio dependency.
- **Native video surfaces** (2026-11-28): timestamp resolve/readback buffers are pooled, redundant
  uniform uploads are skipped against `Staging::lost()`, `max_texture_dimension_2d` is cached, and
  shared-texture/dmabuf copies batch into one `queue.submit` per `prepare()`. Windows Media
  Foundation moved its seek state to explicit machines (`LayerChannel`, `EosPhase`, `StreamTrack`,
  `Landing`, `AudioSkip`).
- `El::rotate` documents that `native_surface`, `video` and `effect` turn with the isolated layer
  (2026-11-30); the Windows video layer leaves its upright visual on the frame a clip enters a
  turned layer.
- **Wide color** (2026-11-28) is P3/EDR on macOS; it is not our scRGB HDR (§1).

**Lesson.** Runefin's player decodes audio itself and takes the native surface for video. The new
`AudioOutput` is a candidate for moving that decode out of the app later; today the native-surface
uniform cache and batching apply for free at the pin.

### 2.7 Shell, platform and the Linux frame

- **`wayland-csd-title`** is now a default feature: plain system-decorated windows on GNOME show
  their title in `sctk-adwaita`'s headerbar, and the title-font lookups run off the main thread.
- **`App::titlebar` is the only bar on GNOME** (2026-11-25): Rune draws the caption buttons the
  desktop's layout names, reports chrome insets, resizes from an in-edge band and handles
  double-click maximize / right-click window menu. `RUNE_LINUX_FRAME=0/1` overrides it.
- Wayland WM-state live fixes, X11 `PropertyNotify` wake, XIM dead-key/IME fixes, per-window app id,
  graceful teardown, primary selection, layer-shell physical keys.

**Lesson.** Desktop mode on the Steam Machine is stock Plasma, so the GNOME frame work is not on our
path; `wayland-csd-title` is already in the default feature set, and Runefin builds with
`default-features = false`, so nothing changes for the TV build.

### 2.8 Perf and memory at rest

- **Memory at rest** (2026-11-26): a resting window/overlay/tab evicts unused text layouts, compacts
  dormant scene slots, prunes exited paths and shrinks oversized node/memo/paint/accessibility
  buffers; `rune-kit` evicts stale Markdown, syntax and table-width caches.
- **Thermal pacing** (2026-11-28): macOS `DisplayLink` follows `NSProcessInfo.thermalState`, Low
  Power Mode caps external high-refresh displays, and `App::unfocused_fps` caps visible unfocused
  windows.
- Paint-keep quantizes hairlines and shape strokes on the 1/64 px grid at non-dyadic scales (4/3,
  5/3), and `El::pixel_snap(false)` now keeps exact unquantized coordinates.

**Lesson.** The TV app idles on a paused player for hours; `rest` shrinking the caches is the
difference between a flat memory line and a slow climb. The hairline fix matters on the 4K TV's
1.5× scale, where the rule lines were the first thing to look soft.

---

## 3. The community app: `anomalyco/opencode-rune` at `495fbb7`

The shipping OpenCode Desktop build now pins Rune at **`45e23755`** — the exact upstream tip this
merge is based on — which is the strongest signal that the merge base is a good one. Since the
2026-11-26 review it added `session-view` (an embeddable transcript timeline), `browser-pane` and
out-of-process `browser-engine`/`office-engine` sidecars, `opencode-plugin-spec`/`-runtime`
(Luau plugins), an i18n catalogue, and `update-delta`/`tar-zst` for patching.

Patterns worth taking:

- **An embeddable view as a host trait.** `session-view` exposes `ViewState`, a `TimelineHost`
  trait, a `delegate_view_state!` macro for the seven accessor pairs, a `poll(state, now, tx)`
  driver and render functions (`read_only`, `timeline_area`, `overlays`). A screen becomes a crate
  that any host can mount, and the host owns state and effects. Runefin's next state split can use
  the same seam: `LibraryHost`, `DetailHost`, `PlayerHost` traits with the screens reading through
  them.
- **Guardrails as scripts**: dependency-layer and cycle checks, a 1,500-line ratchet, folder-shape
  limits, dialog-size presets (`Normal`/`Large`/`XLarge`), and a cursor allowlist with a justifying
  line per call. Runefin already has file-size exceptions and a design-token contract; the
  dialog-size-preset idea fits `theme.rs` directly.
- **One Rune rev for every dependency and patch**, enforced by a script. We already pin the same
  rev for `rune` and `accesskit_atspi_common`; a guardrail assertion is one line in
  `scripts/guardrails.sh` and would catch the next half-bump.
- **Deliberately not adopted**: their "no tests, application code is truth" policy. Runefin's
  `Runtime` tests are the reason a 10-foot focus model survives changes; keep them.

---

## 4. Mapped to Runefin

| Area | Pattern | Where it lands |
|---|---|---|
| Library grid | `El::directional_focus` | `screens/library.rs` grid/list containers; replaces index maths in `tv_focus.rs` |
| Return on TV | `Cx::press_on_return()` | adopted in `view` while `big_screen`; the fork global is gone |
| Rail | `El::current(Current::Page)` | active rail item, announced by AT-SPI |
| Cards, OSD | `El::a11y_action` | "Play", "Add to queue", "Mark watched"; progress with `live_range_value` |
| Exits | `Transition::fade_last(0.2)` | rail/dialog slide-outs that currently fade over their travel |
| OSD glow | `MotionIntent::COMPOSITE` | the text over its blurred glow stops reporting ink overlap |
| Theme | `system_text_scale`, `system_increased_contrast`, `system_reduced_transparency` | `theme.rs` type step + border strength; blur falls back to fill |
| Library/downloads | pinned overscan floor, region row reuse, scoped layout reads | `library.rs`, `downloads.rs`, detail hero measurement |
| Player | native-surface uniform cache/batching (free at the pin) | `player.rs`; `AudioOutput` is a later option for its own decoder |
| Rest | memory at rest (free at the pin) | long-lived paused-player sessions |
| HDR | `apply_hdr_output` + `select_surface_format_for` | keeps scRGB on Linux/Windows; P3 wide color untouched |

**Not adopted now.** `wayland-csd-title`/GNOME custom frames (desktop stays stock), Luau plugins,
the web mirror, `ColorPicker`, `VirtualItems`, `ZoomPan` and the audio API. They stay upstream
features, not app work.

---

## 5. Verification

- Fork: `cargo check -p rune --all-targets` clean; `git diff --stat upstream/dev` = 53 files,
  +789/−63.
- Rune's lib suite on the merge: **4690 passed, 3 failed, 15 ignored**. One is the fork's known
  macOS artifact (`precompiled_builtin_and_windfoil_metallibs_match_rune_wgsl` reports the HDR
  `rune-media/video.wgsl` hash missing from the Metal table; only `scripts/precompile-metal-shaders.sh`
  on a Mac can regenerate it). One is a baseline failure on pristine `upstream/dev` in this
  container (`virtual_selection_tests::cmd_a_and_select_all_text_over_55_virtual_rows_copy_every_row`).
  The third, the async font-fallback wake, is load-sensitive and passed on a rerun.
- Pin: `crates/runefin/Cargo.toml` and the workspace `[patch.crates-io] accesskit_atspi_common`
  both at `c8dacb13b`.
- Runefin at the pin: `cargo check -p runefin --all-targets` clean, `scripts/check.sh` green
  (**508 app tests, 27 ignored**, clippy, guardrails, release build). No app code change was
  needed; the HDR path, design-height scale and injected keys keep their APIs.
- `scripts/snapshots.sh`: no block moved. 14 committed views differ only at glyph edges — mean
  channel delta 0.02–0.23/255, at most 1.3 % of pixels differing (0.8 % by more than 8), max 64
  on a single edge pixel. Upstream's text stack lands glyphs a fraction of a pixel apart; the
  largest changes are the text-dense `home-big` and `library-big`.
