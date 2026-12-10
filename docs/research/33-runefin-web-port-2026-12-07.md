# Runefin on the web — port and performance, 2026-12-07

**Verdict.** Runefin builds and runs in a browser. The full browse client works against the real
server — sign-in state, Home with its billboard and rails, real posters, the libraries strip, the
rail — and it holds **60 fps at rest** under a software renderer while the page loads. The load is
no longer a frame-loop problem: `fetch` on Rune's JSPI task fibers took the first synchronous
transport's 4.2 s stall down to first content in **0.70–0.91 s**, with 0–2 frames of about
100–134 ms during the load. **Playback works too**: a Jellyfin stream opens in Rune's web video
player, the native OSD seeks and pauses it, and the server receives start/progress/stop reports.
Downloads work too — the bytes live in the browser's private file system and play offline.
MPRIS, the tray, the gamepad and the native image cache stay native.

A Tizen 9 TV package and its engine limits are investigated in
[`36-tizen-9-packaging-2026-12-08.md`](36-tizen-9-packaging-2026-12-08.md).

Compared with the official web client, Runefin reaches Home in a similar time on a LAN but transfers about 3.8× the bytes: see
[`34-runefin-vs-jellyfin-web-benchmark-2026-12-07.md`](34-runefin-vs-jellyfin-web-benchmark-2026-12-07.md). Screen-to-screen interaction latency is in
[`35-interaction-latency-2026-12-07.md`](35-interaction-latency-2026-12-07.md).

This follows the spike in
[`32-runefin-web-spike-2026-12-07.md`](32-runefin-web-spike-2026-12-07.md), which predicted that
the UI would port and the data/playback layers would not.

## 1. What was built

| Area | Change |
|---|---|
| App shape | `crates/runefin/src/main.rs` moved to `lib.rs`; a 5-line `main.rs` calls `runefin::run_native()`. A `run_web()` builds the same `AppSpec` (setup, poll, on_key) for the browser. |
| Entry | New `crates/runefin-web`: a `cdylib` with the JSPI entry the page calls (`start`, and `start_plain` without JSPI), plus `web/index.html`; `scripts/web-build.sh` installs the page over Rune's generated one. Workspace member. |
| HTTP | `crates/jellyfin-api/src/http.rs` and `crates/seerr-api/src/http.rs`: one request function, `ureq` on native and `fetch` on wasm, waited on by Rune's task fiber (JSPI). A synchronous `XMLHttpRequest` remains the fallback for calls outside task work and for browsers without `WebAssembly.promising`. Every client call goes through it (15 call sites). Downloads' streaming read stays native. |
| Configuration | `Config::load`/`save` use `localStorage` under `runefin.config` on wasm, same TOML and device id; the file stays native. A fresh browser profile gets a device id from the clock and a random draw (`std::process::id()` panics on wasm). History and checkpoints move to `runefin.history` and `runefin.positions`; the Home snapshot moves from the cache directory to `runefin.home`, so a reload paints its rails before the API answers. Clearing history and the CSV/preferences exports use the browser's download. Downloads keep their manifest in `runefin.downloads` and their files in OPFS (`runefin-downloads/`); the streamed body reports progress, and playback opens a blob URL. |
| API | `Client::item` now asks for `fields=…,UserData`, so a `runefin://play/<id>` link resumes at the server's position instead of starting from zero. |
| Browser history | Every route change pushes a `history` entry; the browser's Back runs the app's own Escape path (close a panel, then step back through the routes). Forward is ignored because the app has no forward stack. The URL stays the page's, so deep links still use the hash. |
| Networking | `Worker::new` starts no workers on wasm; `Worker::spawn` and each image request become `rune::task::spawn` task work, so their fetches suspend a fiber instead of the page. Web images use Rune's URL cache: the browser fetches and decodes them off the main thread and hands back the cache entry, so no image bytes cross into wasm; the byte path remains for a poster whose Primary is broken and needs its Backdrop. A download is a task too: it streams the response body into OPFS with progress. |
| Native services | Tray, MPRIS, gamepad, mpv handoff, idle inhibitor and the media-ready marker are target-selected stubs. The startup wake thread and the `systemd`/signal paths are native only. |
| Player | `player_web.rs` is `rune::Player` (`web-video`) behind the native `Player` API: a Jellyfin stream is an `HtmlVideoElement` drawn through the same `NativeSurface`, with position, duration, pause, seek, rate and volume mapped. `start_at` waits for the media's facts (up to 6 s) so an unsupported codec returns the native path's failure and the existing transcode retry runs. A transcode's HLS URL is rewritten to the same transcode as one progressive MP4, which a browser can play. Selecting an audio track asks the server for that `AudioStreamIndex` and comes back at the same position. The OSD preview clock still lays the chrome out. |
| Time | `std::time::Instant`/`SystemTime` replaced by `rune::time::Instant`/`SystemTime` (18 files), which are the page clock on wasm. Rune's docs ask for this; the std clock panics on `wasm32-unknown-unknown`. |
| Rune features | Native: `x11`, `wayland-csd-frame`, `dbus`… Web: `embedded-fonts`, `svg`, `accessibility`, `webgl`, `web-video`, `default-features = false`. |

Two fork fixes were needed on the way and are in `runefin/player` at `90b599c92` (parley web
gates) and `f9aa9b0a4` (synchronous GL links without the vendored wgpu-hal). The app pin did not
move for them; see the fork commits.

## 2. Build

```sh
scripts/web-build.sh --out target/web     # RUNE_DIR, or ../rune beside this repository
python3 scripts/web-serve.py --port 8000 target/web
```

`scripts/web-serve.py` sets `application/wasm` and gzips the wasm and JS (`Content-Encoding:
gzip`, cached in memory), which is how a static host should ship the 18 MB binary; plain
`http.server` sends it raw.

- **Cold build 98 s** (Rune + the app, 6 jobs); incremental **22 s**.
- **Shipping wasm 18,120,127 B (18.1 MB), 6,772,134 B gzip, 4,953,945 B brotli**; `app.js` 212 KB (25 KB brotli). The build writes the `.br` copies and the reference server prefers them; the page names the assets by a hash of the wasm so a new build is not hidden by the long cache.
- A `--names` build used for stack traces is 27.7 MB / 7.86 MB gzip.
- wasm-bindgen-cli must match the lock: **0.2.130**.
- The page is a single full-window canvas; no COOP/COEP, no SharedArrayBuffer.

## 3. Verified

Headless Firefox 161 on Linux, software WebGL (SWGL), page served from `127.0.0.1`, real session
seeded into `localStorage`, the real server at `https://<server>`:

- **It renders the real account.** The screenshot shows `Ranma ½` as the Continue Watching
  billboard with its artwork, Resume/More info, the Continue watching rail (Ranma ½, 28 Days
  Later, Top Gun: Maverick, Dredd ×2, Captain Marvel, Friends) and the eight-library strip
  (Comparativa, Live TV, Movies, Películas, Recordings, Shows, All 8).
- **First real content in 0.70–0.91 s** across runs (warm server, warm browser cache); the
  canvas exists at about 190 ms. With a **fresh browser profile and gzip**: canvas **323 ms**,
  first content **922 ms**, with about 6.76 MB compressed for the 18.1 MB wasm; a
  reload with the code cache takes 150 ms / 622 ms. Brotli and the stored Home snapshot later
  bring this to **0.62–0.64 s cold and 0.41 s warm**; see report 34.
- **53 Jellyfin requests**, about 1 s summed request time, 3.2 MB of artwork. The requests
  overlap: 318–333 frames were drawn during the 6 s load, p50 17 ms, with 0–2 gaps of
  101–134 ms.
- **What the frames are made of.** Blocking every `/Images/` request (a test probe) moves first
  content from 0.84–0.86 s to **0.56–0.59 s** and leaves **one 100–117 ms frame**: Home's data
  and layout/text work. Blocking the full Inter faces as well does not remove it, so it is not
  font loading. The artwork adds the other ~0.28 s of first content and 1–2 frames of
  100–134 ms (decode and Rune's mip chains), not network time.
- **Idle: 240 frames in 4 s, p50 16.7 ms, p95 17.3 ms, max 17.6 ms** — 60 fps at rest on a
  software rasteriser.
- **Playback: 240 frames in 4 s, p50 16.7 ms, p95 17.3 ms, max 17.6 ms** while a 1080p H.264
  episode plays. Pause holds the clock (`0:08 → 0:08`), play resumes it, +10 s twice moves
  `0:05 → 0:28`, and the server receives `PositionTicks` 15.5 s, 27.1 s and 18.6 s in the
  progress payloads. An HEVC Main 10 title also plays (1:03:12 resume point).
- **First run, with no stored session, shows the Connect screen** rather than a blank canvas. That
  path had been masking a `std::process::id()` panic (a page has no pid) in the device id.
- **History and resume survive a reload.** A 37 s play wrote `runefin.positions` (37,469 ms) and a
  `runefin.history` entry (`played_ms` 37,469); both were still there after a reload, and Home
  painted. Settings' **Clear history** emptied the key, and the CSV and preferences exports
  downloaded files with the right contents.
- **Transcoded playback and audio switching.** `2001: A Space Odyssey` (H.264 with DTS/TrueHD
  tracks) direct-play failed and the retry's HLS `master.m3u8` was rewritten to a progressive
  MP4: the film played with the correct 2:28 runtime. Its audio menu listed 12 tracks; choosing
  a Dolby Digital one sent `AudioStreamIndex: 3` with `StartTimeTicks` at the current position,
  and the new stream resumed at 0:15 and reached 0:20 six seconds later.
- **Downloads.** The episode's **Download to this device** streamed 126,276,736 bytes into OPFS
  (progress in the detail label), the Downloads page listed it, and **Play** opened it from a
  blob URL (`0:09`, playing). **Remove** emptied the manifest and the OPFS folder.
- **Text subtitles.** The subtitle menu listed the external SUBRIP track next to the PGS ones;
  selecting it drew its cue over the film ("Here you are, sir. Main level, please." at 25:43),
  exactly the SRT line. The 25:43 cue also confirmed the transcode timeline: a server position of
  25:40 resumed at 25:30 (the app's ten-second rewind) and the OSD reached 25:45.
- **Search.** Typing `ranma` returned one show and eleven episodes, with the same cards and Play
  buttons as the native screen.
- **Resize and narrow windows.** Resizing 1366×768 → 900×650 reflowed the canvas and the
  rails; at Firefox's 500×758 minimum the rail, billboard, rails and library chips all fit, and
  the billboard title ellipsizes (`2001: A Spac…`) instead of clipping at the edge. The wide
  layout is unchanged.
- **Browser Back.** Home → Libraries → a library pushed three entries; Back returned to the hub,
  then Home, with the page's marker still set (no reload). Forward left the route where it was.
- **Seeking a transcode.** On a progressive transcode, "Go to time" `25:45` restarted the
  stream there and the OSD read `25:55` fourteen seconds later; a `+10 s` step then moved to
  `26:08` without a reload. The restart's `StartTimeTicks` was the target and the stream's clock
  was offset back to file time.
- **Live TV and Seerr.** The Live screen listed four channels with now/next, guide, favourites
  and refresh; clicking a channel refused playback with the HLS explanation and did not disturb
  the guide. The Seerr probe, with the real address and key, reported the CORS cause instead of
  a transport string.
- **Playback, driven by the page's own controls.** `#runefin://play/<id>` opened a 1080p H.264
  episode: the OSD showed `0:08`, Pause froze it at `0:08`, Play resumed to `0:11`, two +10 s
  presses moved `0:05 → 0:28`, and Back returned to Home. The server received the start,
  progress (15.5 s, 27.1 s, 18.6 s) and stop bodies with the right `PositionTicks`. An HEVC Main 10
  film resumed at `1:03:12` and played.

- **The browse path, walked with a pointer.** Home → Libraries (eight cards) → Movies (200 items,
  posters, 4K/HDR badges, sort/filter chips) → a poster → the detail page (TMDb 7.5, Rotten
  Tomatoes 87%, cast, "Play from the beginning") → playback. The library grid and detail page
  render their real artwork and metadata.

Screenshots: `/tmp/opencode/runefin-web-headless.png` (Home), `nav-grid.png` (Movies),
`nav-detail.png` (a film), `runefin-web-playing.png` (a film playing), `runefin-web-seek.png` (the
OSD after two +10 s presses) and `runefin-web-final-playing.png` (the shipped page, no test probe).

Native verification is unchanged: `scripts/check.sh` green (512 tests, 27 ignored, clippy,
guardrails, release build) and `scripts/snapshots.sh` byte-identical.

## 3b. Port coverage

| Surface | Browser build |
|---|---|
| Connect / sign-in, Quick Connect | yes |
| Home: billboard, rails, libraries strip | yes |
| Libraries: grids, sort, filters, list/grid | yes |
| Search (title/actor/genre) | yes |
| Detail, person, cast, ratings, collection actions | yes |
| Playback: direct play | yes |
| Playback: server transcode | progressive MP4 (HLS rewritten) |
| Seek | local; >30 s restarts the stream |
| Audio tracks | switch via a restart at the position |
| Text subtitles (SRT/ASS) | yes, drawn by the app |
| Bitmap subtitles (PGS/VobSub) | desktop only (labelled) |
| Live TV | guide/reminders; playback needs HLS (desktop only) |
| History, checkpoints, preferences | `localStorage` |
| Home snapshot | `localStorage` (`runefin.home`), painted while the API refreshes |
| Downloads | OPFS files + `localStorage` manifest + blob playback |
| Settings (all tabs) | yes; folder picker replaced by browser storage |
| Seerr companion | needs Jellyfin… Jellyseerr CORS; probe explains |
| Deep links (`#runefin://…`) | yes |
| Browser Back | yes; Forward not wired |
| Tray, MPRIS, gamepad, single-instance, notifications | desktop only |
| Window resize / narrow layout | reflows to 500 px, hero title truncates |

## 4. What does not work yet

- **Native-only surfaces:** the image disk cache, MPRIS, tray, gamepad (the Gamepad API is not
  polled), system `runefin://` links, single-instance and desktop notifications. A page's own `#runefin://` hash links do work. History, checkpoints and
  preferences live in `localStorage` (`runefin.history`, `runefin.positions`,
  `runefin.config`), the Home snapshot in `runefin.home`, and the Settings exports download them as files.
- **Interaction coverage.** A real pointer through Marionette drives the player (pause, play,
  seek, Back) and its buttons report bounds through the a11y mirror; the rest of the app's
  navigation has not been walked that way yet.
- **Token storage** is `localStorage` (XSS-exposed). A production deployment wants a short-lived
  token or an HttpOnly cookie from a small same-origin proxy.
- **CORS** is required from Jellyfin for JSON *and* images; this server allows `*`.

- **Task fibres need JSPI.** The fast path is `fetch` awaited on a Rune task fibre, which needs
  `WebAssembly.promising` (Firefox 161 and current Chrome have it). Without it the page calls
  `start_plain`, requests fall back to synchronous XHR, and the app still works with the old
  stalls.
- **The last load frames** are now attributed: one ~100 ms frame is Home's data and
  layout/text; the artwork adds 0.28 s of first content and 1–2 frames from decode and Rune's
  mip chains. Splitting either is the next step, not a defect in fetching.
- **Image subtitles.** PGS/VobSub need the native decoder; the web subtitle menu names those
  tracks with "Desktop app" instead of offering a selection that cannot work. Text (SRT/ASS)
  subtitles are drawn by the app and work.
- **Live TV playback.** The tuner's stream is MPEG-TS/HLS, which a page cannot play without an
  HLS library; the web build refuses a channel with that explanation. The guide, "what is on
  now", reminders and favourites all work.
- **Seerr.** Jellyseerr sends no CORS headers by default, so the browser cannot call it even
  when the desktop app can. The Settings probe says so; the companion works from the desktop
  build or behind a proxy that allows the page's origin.
- **Web playback limits.** A file the browser can decode (H.264/VP9/AV1 with AAC/MP3/Opus/FLAC)
  direct-plays; anything else (HEVC on some systems, DTS/TrueHD, a bitrate cap) is transcoded as
  one progressive MP4, because a browser cannot play Jellyfin's HLS. A jump larger than 30 s
  asks the server for a new stream at the target (a short reload); smaller steps stay local. An
  audio switch costs the same short reload: the server is asked for that `AudioStreamIndex` and
  playback resumes at the position. Bitmap subtitles
  (PGS/VobSub) still need the native decoder; text and ASS cues are drawn by the app as on the
  desktop. A browser's autoplay policy can leave the first `play()` paused until the reader
  presses play.

## 5. Next steps

1. Bitmap subtitles (the last playback surface still native).
2. Split the measured load work: one ~100 ms frame is data/layout/text, and the artwork adds
   0.28 s plus 1–2 frames of decode/mips.
3. Only then consider the web client a companion target worth shipping.
