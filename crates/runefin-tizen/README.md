# runefin-tizen

Runefin's Tizen native cdylib. The .NET ElmSharp shell owns the window, the Ecore frame timer
and AVPlay; this library owns the Rune app and renders into the Evas window's Wayland surface
via Rune's embedded `LayerHost`.

- `include/runefin_tizen.h` is the C ABI contract: start/frame/resize, key and pointer input,
  lifecycle, and the Stable key/pointer constants the .NET shell maps to.
- The Rust side is a thin FFI and lifecycle wrapper around `runefin::tizen::app` and
  `rune::embed::LayerHost`; all UI, state and networking stay in `crates/runefin`. It enables
  Rune's Reduce Transparency mode for the TV's GLES stack, and the `tizen` theme fallback
  drops expensive blur layers in favor of translucent fills and flat text shadows.
  `src/player.rs` is the initial AVPlay backend (loaded with `dlopen`), and the library
  reports the in-app video rect to it for AVPlay's `DST_ROI` display.
- On the host, `cargo test -p runefin-tizen` checks the key map, argument validation and the
  unstarted no-op contract. Cross builds use the Tizen 6.0 rootstrap, targeting
  `armv7-unknown-linux-gnueabi` first for the S90C (its shell reports `armv7l`).

See `docs/design-tizen-native.md` §4 and `docs/research/37-tizen-native-phase0-2026-12-13.md`.
