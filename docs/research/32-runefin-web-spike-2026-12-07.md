# Runefin on the web — spike, 2026-12-07

**Verdict.** The UI is portable: Rune renders the same views on `wasm32-unknown-unknown` through
WebGPU (WebGL2 fallback), and after one small fork fix the framework compiles for the web. The
app as a binary is not portable, and the blocker is not Rune — it is the data, playback and
storage layers. A **read-only browse build is a credible M-sized project** (roughly 2–4 weeks of
focused work); full playback parity is a larger, open-ended one.

## 1. What was tried

| Check | Result |
|---|---|
| `rustup target add wasm32-unknown-unknown` | ok |
| `cargo check -p rune --target wasm32 --no-default-features --features embedded-fonts,svg,accessibility,webgl` | **clean after one fork fix** |
| `cargo check -p jellyfin-api --target wasm32` | fails: `getrandom` compile_error, then `ring`/`rustls` |
| `cargo check -p runefin --target wasm32` with native deps target-gated | fails at the same `rustls`/`ring` wall |
| Rune's own web recipe (`crates/rune/WEB.md`, `scripts/web-build.sh`) | exists: wasm-bindgen 0.2.129, one canvas, no COOP/COEP |

The fork fix: `window::apply_hdr_output` is ours and was compiled on every target, but it calls
`window::is_wide_color_config`, which upstream gates to native. It is native-only now (commit
`b9c91a78b` in the fork), and `rune` compiles for the web.

## 2. Why the API layer blocks it

`jellyfin-api` and `seerr-api` build on **`ureq` 3.5**, a blocking TCP client over rustls:

```
ureq -> rustls -> ring
```

`ring` has no `wasm32-unknown-unknown` backend (`SystemRandom` does not implement
`SecureRandom`), and `getrandom` needs its `js` feature even before that. Swapping the provider
would not help: a browser gives no TCP, only `fetch`. The browser owns HTTP, TLS and connection
pooling.

The good news is the seam is small: **11 `ureq` call sites** across the two API crates, behind
small client methods. A `Transport` trait (request → status, headers, bytes) with a native
`ureq` implementation and a web `fetch` implementation would contain the change. On the web side
the request runs as a JS promise; Rune's `task::spawn`/`task::serve` (JSPI) or a promise → waker
adapter drives the same `Latest` latest-wins state the app already uses.

## 3. What the app would need

The app is 64,044 lines. 26 of 71 files touch a native API, but the coupling is concentrated:

| Area | Lines / calls | Native today | Web replacement |
|---|---|---|---|
| `screens.rs` + `screens/` | 18,566 | pure Rune | none |
| `state.rs` + `state/` | 17,463 | mostly pure | storage adapters for config/history |
| `main.rs` | 10,005 (≈2.5k production, rest tests) | run loop, single instance, deep links, signals | a `lib` entry + `wasm_bindgen(start)` |
| `player.rs` | 1,169 | GStreamer appsink + DMA-BUF | Rune's `web-video` / `El::video` (`HtmlVideoElement` + `requestVideoFrameCallback`) |
| `dmabuf_sink.rs` | 377 | DMA-BUF | drop |
| `mpris.rs` | 464 | D-Bus | drop |
| `handoff.rs` | 293 | mpv JSON IPC | drop |
| `downloads.rs` / `config.rs` / `history.rs` | 1,825 | filesystem | localStorage (config), IndexedDB/OPFS (history, downloads) |
| `std::thread` | 81 sites | worker threads | Rune tasks / fetch callbacks (`spawn` exists but panics on wasm) |
| `std::fs` / `std::process` | 149 sites | real I/O | cfg out; they compile for wasm but fail at runtime |

So a green `cargo check --target wasm32` is not the milestone — the runtime paths must be
replaced. The milestone is a page that renders Home with live data.

## 4. A plausible plan

- **P0 — framework (done).** `rune` builds for wasm; add a `wasm32` check to CI so the fork stays
  web-buildable.
- **P1 — browse, about 2 weeks.** `Transport` seam + web `fetch`; split the binary into a `lib`
  with a wasm entrypoint; config in `localStorage`; cfg out every native service. Home,
  Libraries, Library, Detail and Search then work against the real server. Suggested shape: a
  `runefin-web` crate that reuses `screens`/`state` through the same entry points, rather than
  cfg-gating the binary in place.
- **P2 — player, 1–2 weeks.** `El::video` with the Jellyfin stream URL (direct play, or a
  transcode URL), the existing OSD and reporting; WebVTT subtitles. Codec support is the
  browser's: no DTS/TrueHD passthrough, HEVC depends on the platform.
- **P3 — open-ended.** HLS (needs `hls.js` outside Safari), downloads to OPFS, live TV, gamepad
  through the Gamepad API, PWA/offline. MPRIS, Steam handoff, single instance and deep links stay
  native.

## 5. Risks and open questions

- **CORS is the first external question.** Served from a different origin, the browser needs
  `Access-Control-Allow-Origin` from Jellyfin for both JSON and images; the app's image textures
  also need a CORS-clean fetch. Verify against the real 12.4 server before building P1, and
  decide between a reverse proxy and serving the page from the Jellyfin origin.
- **Rune's web target is experimental**: WebGPU/WebGL2, wasm-bindgen pinned to the lock's
  version, no threads. The 10-foot focus and key model is fine, but animation cost on a TV
  browser is unmeasured.
- **Size**: Rune plus the app will be roughly 10–20 MB of wasm (4–8 MB gzipped); fine on a
  desktop, heavy on a TV.
- **Auth**: a bearer token in `localStorage` is XSS-exposed; the native app keeps it in a 0600
  file and wipes the heap copy.
- **Autoplay**: browsers require a user gesture; the app already starts playback from a click.

## 6. Recommendation

Spend two days on the CORS answer and a `Transport` skeleton before committing to P1. If the
server allows the origin, build the read-only web client as a separate crate; treat playback as a
second, independent decision. The native app remains the primary target — the web build is a
companion, not a replacement.
