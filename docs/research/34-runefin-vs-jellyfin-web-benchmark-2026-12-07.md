# Runefin web vs the official Jellyfin web client — benchmark, 2026-12-07

**Verdict.** On the same server and account over a LAN, both clients reach the Home screen in
well under a second: Runefin is **tied cold** (both about **0.64 s**) and now **faster on a warm
start** (**0.41 s** against the official client's **0.48 s**), and both hold **60 fps** at rest
(p95 17.3 ms). The difference is on the wire: the official client transfers **2.36 MB** to draw
Home, Runefin **about 9.0 MB**, most of it an 18 MB wasm (4.95 MB brotli). Runefin paints its
first frame earlier (canvas at ~0.29 s) but pays for that with a much larger download; the
official React client uses many small bundles (81 JS files) totalling 1.44 MB.

This follows the port report
[`33-runefin-web-port-2026-12-07.md`](33-runefin-web-port-2026-12-07.md).

## 1. Method

| | |
|---|---|
| Server | Jellyfin 12.4.0 at `https://<server>`, same account (Continue Watching populated) |
| Browser | headless Firefox 161, software WebGL, window 1366×768 (682 px viewport) |
| Clients | Runefin from the final `wasm` build, precompressed Brotli, served from `127.0.0.1`; jellyfin-web from `/web/`, Brotli over HTTPS/2 from the LAN server |
| Cold runs | fresh profile, **HTTP cache disabled** (`browser.cache.*`, `network.http.use-cache`), jellyfin-web's service worker removed and Cache Storage cleared before each run; Runefin has no service worker |
| Warm runs | same profiles with the cache enabled; jellyfin-web's service worker removed before each run (HTTP cache still warm) |
| Metric | poll every 50 ms for Home content (Runefin `CONTINUE WATCHING`, jellyfin-web `Continue Watching`), then 4 s of `requestAnimationFrame` |
| Repeats | 3 cold and 3 warm measured runs per client; medians reported |

Runefin's API and image requests are cross-origin from the page, and Jellyfin sends no
`Timing-Allow-Origin`, so Resource Timing reports **0 bytes** for them. The byte total for
Runefin was measured with a test-only `fetch` tap that sums `Content-Length` (a CORS-safelisted
response header) for the API, images and fonts, plus Resource Timing for the same-origin wasm,
JS and fonts. jellyfin-web is same-origin with its API, so its Resource Timing total is complete.

## 2. Cold (no HTTP cache, service worker removed)

| | Runefin | jellyfin-web |
|---|---|---|
| Canvas / first DOM signal | **~0.28 s** canvas | — |
| First contentful paint | 0.03–0.07 s | 0.085–0.093 s |
| Home content visible | **0.62–0.64 s** (median 0.64) | **0.52–0.64 s** (median 0.64) |
| DOMContentLoaded | 0.12 s | 0.13–0.14 s |
| Requests | ~125 (67 local + 58 cross-origin) | 125 |
| Wire bytes | **~9.0 MB** | **2.36 MB** |
| — wasm | 4.95 MB brotli (18.1 MB decoded) | — |
| — JS | 0.10 MB (9 files) | 1.44 MB (81 files) |
| — images | 3.35 MB | included in total |
| — API | 0.14 MB | included in total |
| — fonts | 0.44 MB | included in total |
| Idle frames (4 s) | 240, p50 16.7 ms, p95 17.3, max 17.5 | 240, p50 16.7, p95 17.3, max 17.5 |

## 3. Warm (HTTP cache enabled)

| | Runefin | jellyfin-web |
|---|---|---|
| Canvas | **~0.30 s** | — |
| FCP | ~0.03 s | 0.03–0.05 s |
| Home content visible | **0.40–0.42 s** (median 0.41) | **0.48–0.52 s** (median 0.48) |
| Transfer | 0 B (cached) | ~5 KB (cached) |
| Idle p95 / max | 17.3 / 17.5 ms | 17.3 / 17.5 ms |

Warm Home now paints the rails from the same snapshot the desktop app keeps on disk, moved to
`localStorage` (`runefin.home`) for the page: wasm init is ~0.30 s, then the last rails are drawn
while the API refreshes them. Before that cache the warm run took **0.77 s**; the content was
gated by the same Home requests as a cold start. The official client still saves more on a warm
start than Runefin's cold-to-warm drop, because its JS comes from cache and its React/DOM path is
lighter; it no longer wins the warm comparison.

## 4. What the numbers mean

- **Time to Home is comparable on a LAN.** Both are sub-second cold and warm; Runefin is now
  slightly ahead on a warm start (0.41 s against 0.48 s) and tied cold.
- **Runefin is ~3.8× heavier on a first visit.** The 18 MB wasm (4.95 MB brotli) dominates; the
  official client's 1.44 MB of JS across 81 files is much smaller but needs 125 requests for the
  screen. On a slow link the wasm is the difference between a page that opens in ~2 s and one
  that takes ~7 s at 10 Mbps. Repeat visits paint from the local snapshot while the API and
  3.35 MB of artwork refresh behind them.
- **Runefin paints its first pixels earlier** (canvas ~0.28 s, FCP earlier) because one canvas and
  one wasm replace a large React/DOM boot; jellyfin-web's first paint is later but its text Home
  arrives sooner.
- **Both are 60 fps at rest** under software WebGL (p95 17.3 ms), so a canvas renderer costs
  nothing at idle compared with the DOM client.
- **Request count is a tie** (~125 each): Runefin's single large binary trades bytes for far
  fewer asset requests, while jellyfin-web spreads a small payload over many chunks.

## 5. Limits of this benchmark

- The network paths differ: Runefin's page and assets are on loopback, jellyfin-web's on the LAN
  server. Bytes and frame times are comparable; a few tens of milliseconds of transfer time favour
  Runefin.
- Timings come from 50 ms polling, not a browser trace, so ±50 ms.
- Playback, search and navigation were not compared here; they are measured in
  [`35-interaction-latency-2026-12-07.md`](35-interaction-latency-2026-12-07.md), where a warm
  Home → film detail paints its seeded page in 27 ms and the rest of the item at 210 ms, against
  jellyfin-web's 152 ms full detail.
- jellyfin-web's service worker was removed to measure the network, not the PWA cache; a real
  second visit with the worker enabled would be faster than the warm row.

## 6. If the wasm size matters

Brotli is now the default: the build writes `app_bg.wasm.br` (4,953,945 B against 6,772,134 B
gzipped, 27% smaller), and the reference server prefers it. `wasm-opt -Oz` (Binaryen 123) was
tried and **not** adopted: it cut the raw binary 12% (15.9 MB) but the brotli copy grew to
5,155,449 B, so the delivered size got worse. Rune's build already uses `opt-level=s`, thin LTO,
one codegen unit and stripped debug info. The remaining lever is a smaller feature set (a
browse-only build would drop the player and download code) or a streaming/lazy wasm split; until
then treat the first visit as the cost of a native-style client: one 5 MB download, then instant
warm starts and 60 fps.
