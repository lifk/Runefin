# Packaging Runefin for Tizen 9: feasibility, 2026-12-08

**Verdict.** It is feasible as a Tizen **web application** (`.wgt`), and the app now builds for
it, but the default browser bundle does **not** run on Tizen 9 and the fix is a different
compile-time feature set, not a config file. Tizen 9.0 is the 2025 TV platform and its web
engine is **Chromium M120**. The default Runefin web build uses wasm-bindgen's JSPI support,
which emits a `WebAssembly.JSTag` import and `try_table`/`exnref` instructions; those require
**Chrome 137**, so the wasm cannot even instantiate on M120. Building `runefin-web` without its
`jspi` feature produces a module that uses only Chromium-M120-era features and starts. The
remaining cost is architectural: without JSPI every API call is a synchronous XHR that blocks
the UI for the server's round trip. Browsing and playback work, with visible stalls; the Home
snapshot and seeded detail pages soften them. This report records the evidence, the package,
and what still needs a real TV or the TV emulator.

## 1. What Tizen 9 is

- 2025 Samsung TVs run **Tizen 9.0** with **Chromium M120** (2026/Tizen 10 is M130) —
  [Samsung web engine specifications](https://developer.samsung.com/smarttv/develop/specifications/web-engine-specifications.html).
- WebAssembly has been supported since Tizen 5.5, and Samsung documents a WebAssembly workflow
  for TV apps —
  [Samsung WebAssembly overview](https://developer.samsung.com/smarttv/develop/extension-libraries/webassembly/webassembly.html).
- The same engine table lists **WebGL**, **Fetch**, **Web Storage**, **IndexedDB**,
  **CacheStorage**, **CSP Level 2** and **CORS** as available. It lists **Service Worker**,
  **ReadableStream** and **Quota Management** as **not** available on Tizen 9.
- Tizen TV apps are web apps packaged with `config.xml`; the TV profile is `tv` (Samsung's
  samples also use `tv-samsung`). Jellyfin's own Tizen client is the reference package:
  [`jellyfin/jellyfin-tizen`](https://github.com/jellyfin/jellyfin-tizen).

## 2. The hard blocker: JSPI uses features newer than Tizen 9

The default web bundle (still the right build for desktop browsers) is built with Rune's `jspi`
feature and `runefin-web`'s `#[wasm_bindgen(jspi)] start`. That makes wasm-bindgen emit:

- an import of `WebAssembly.JSTag` in `app.js` (`__wbindgen_jstag`);
- a `__wbindgen_jstag` **tag** import in the wasm;
- `try_table` blocks with `exnref` locals to catch and rethrow JS exceptions across suspensions.

Tizen 9's engine has neither `WebAssembly.promising` nor `WebAssembly.JSTag`, and exnref
exception handling shipped in Chrome 137 (Firefox 131, Safari 18.4) —
[WebAssembly feature status](https://webassembly.org/features/). In a browser without it,
`init()` fails before the page's `start()`/`start_plain()` choice:

```
TypeError: WebAssembly.Suspending is not a constructor
```

A dummy `WebAssembly.Suspending` lets `init()` finish, but the JSTag import and exnref
instructions are still unsupported. The page's existing "JSPI or plain" runtime check cannot
rescue this, because the module was compiled for JSPI.

**Fix.** Build without the feature:

```sh
scripts/web-build.sh --no-default-features --out target/tizen-web
```

`runefin-web` now has a `jspi` default feature; without it the `start` export has no JSPI
attribute, Rune's task runners are compiled out, task work runs in 8 ms timer slices, and the
HTTP layer takes its synchronous-XHR path. The resulting wasm:

| | JSPI build | Tizen (no JSPI) |
|---|---|---|
| `WebAssembly.JSTag` / `Suspending` in `app.js` | yes | **no** |
| wasm `try_table`/`exnref` | yes | **no** |
| wasm features used | includes exception handling | mutable-globals, nontrapping-float-to-int, bulk-memory, sign-ext, reference-types, multivalue, bulk-memory-opt |
| raw / Brotli wasm | 18,120,127 / 4,953,945 B | 18,100,823 / 4,949,324 B |

Every feature in the Tizen column is supported by Chromium M120. The non-JSPI build starts in
the current desktop browser and gets through Home and a detail page.

## 3. What the no-JSPI build costs

The app's network layer is synchronous Rust over a transport that is normally `fetch` awaited on
a Rune task fibre. Without JSPI, `can_wait` is false and every API call is a synchronous
`XMLHttpRequest` on the main thread. Images are still fetched and decoded by the browser's URL
cache (asynchronous), so the block is the API round trip.

Measured with the Tizen build served from loopback, the real Jellyfin 12.4.0 server, headless
Firefox 161 at a 1920×1080 window, with the recorder running from page load (a proxy for a TV,
not a TV):

| | Cold (no snapshot) | Warm (Home snapshot) |
|---|---|---|
| Canvas | 111 ms | 101 ms |
| Home content | **1,298 ms** | **614 ms** |
| Worst main-thread gap | 284 ms | 299 ms |
| Gaps over 100 ms | 5 (150–284 ms) | 6 (148–299 ms) |
| Detail page seeded / full item | 10 ms / 250 ms | — |

The frame gaps are the UI freezing while a request is in flight. On a LAN that is roughly the
server's response time; on a slow or remote server the stalls grow. The Home snapshot (written
after the first load) and the detail seed are what keep the warm experience usable. This is the
main reason a Tizen build will feel less smooth than the desktop browser build, and why the next
real optimization would be a transport that can wait without JSPI, not more layout work.

The same test at 1920×1080 with `ui_mode = "big-screen"` renders the TV layout correctly: the
hero, Continue Watching rail, library strip and poster rails fit the 10-foot screen.

## 4. The package

`packaging/tizen/` contains:

- `config.xml` — `tv` profile, `RunefinTv1.Runefin`, `required_version="9.0"`, `access
  origin="*"`, `tv.inputdevice` privilege for media keys, fullscreen metadata, `hwkey-event`.
- `tizen.js` — seeds `ui_mode = "big-screen"` on a fresh install, maps Back (10009) to Escape,
  and translates the media keys to Space/Left/Right; arrows/Enter need no registration.
- `icon.png` — 512×512, from the Steam art.
- `build.sh` — builds the no-JSPI bundle, adds the shim, strips the build's `?v=` hashes (a
  query on a packaged `file://` path is not a cache key), and packages with `tizen` when the
  CLI and a certificate profile are available. Without them it writes an unsigned `.wgt` with
  Python's zipfile.

The unsigned package built here is **about 7.6 MB**: 18.1 MB wasm deflated, `app.js`,
the three Inter faces, the Rune snippets, `config.xml`, `icon.png` and the page. The `.br`
copies and `.d.ts` files are excluded; the wgt is local, not served over HTTP.

Tizen's installation policy requires a **Samsung certificate** on retail TVs (the TV Extension
7.0.1 release notes say only Samsung-signed apps install, and later firmware keeps that rule).
Tizen Studio with TV Extension 9.0 creates the author/distributor certificates; the TV must be
in Developer mode and the host permitted (`tizen install-permit`). This is the one step that
cannot be completed without the user's Samsung account and a TV.

## 5. Playback, remote and storage

- **Playback.** The app's web player is an HTML5 `<video>` with progressive MP4; Jellyfin
  direct-plays H.264/AAC or transcodes to it. Tizen 9 supports the `video` element and MSE; the
  safe request is H.264/AAC, which Jellyfin can always produce. The web path is SDR and may be
  1080p-limited;
  4K/HDR/DRM require Samsung's **AVPlay** API. AVPlay is a separate player backend (not a
  drop-in `<video>`), so it is a later project, not part of this package.
- **Remote.** Tizen delivers arrows, Enter and Back automatically; Back is keyCode 10009.
  Media keys (play/pause 10252, rewind 412, fast-forward 417) need the `tv.inputdevice`
  privilege and registration. `tizen.js` maps Back to Escape (the app's own Back), the media
  keys to Space/Left/Right, and the Exit key (10182) to
  `tizen.application.getCurrentApplication().exit()`. The app's TV layout is used from a fresh
  install, and its focus model already has a remote-first mode.
- **Storage.** `localStorage`, IndexedDB and CacheStorage are available; the config, history,
  checkpoints and Home snapshot already use `localStorage`. Service Worker is not available
  (the app has none). OPFS and `ReadableStream` are not in Samsung's Tizen 9 table, so the
  no-JSPI build **hides the Download action** (`downloads_supported` is false for a build
  without the `jspi` feature) rather than offering one that cannot finish. Browse and playback
  do not depend on it.
- **Network.** The packaged origin is a local `file://` origin, so Jellyfin must allow it;
  the server's `Access-Control-Allow-Origin: *` does. A plain `http://` Jellyfin may hit the
  TV's mixed-content policy; TLS is the tested path.

## 6. What to do next

1. **Try it on a Tizen 9 TV or the TV Extension 9.0 emulator.** Check `webgl2`, the remote
   mapping, sign-in/Quick Connect, playback and the install policy. The emulator is enough for
   layout and keys; its WebGL and video support is weaker than the TV's.
2. **Probe WebGL2 before shipping.** Rune requires WebGL2 (WebGPU first, WebGL2 fallback). If a
   model lacks it, the app cannot draw.
3. **Downloads** are already hidden on the no-JSPI build; if they matter later, add a
   non-streaming (whole-`ArrayBuffer`) path and an OPFS probe.
4. **Consider AVPlay** if 4K/HDR/DRM playback matters; keep the HTML5 player for the rest.
5. **Revisit JSPI** when Tizen ships Chromium 137+ (Tizen 10 is M130, still short). Until then
   the blocking transport is the price of a web app on this platform. A native TV app would be a
   .NET shell loading a native Rune library (not a C++ `.tpk`: the Samsung store does not accept
   one), so it needs a native backend plus that host; X11/Wayland are the current backends, and
   TV native drawing is EFL/GLES. See §7b.

## 7. The lite WASM app runtime: audio-only video and a sluggish UI

The first TV install was classified by Tizen as a **WASM app** because the package contained
`app_bg.wasm`; the app process carried `__AUL_EX_CHECK_IS_WAS_APP Yes` and
`__AUL_EX_CHECK_IS_LWAS_LAUNCHED Yes`, and it was launched by `litewebappservice` rather than the
normal `webappservice`. In that runtime the app was visibly sluggish and HTML5 video played
audio with no picture, while the same bundle behaved normally in a desktop browser.

The fix is to keep the wasm out of the Tizen package under a `.wasm` name. `packaging/tizen/build.sh`
now writes `app_bg.bin` and the page fetches its bytes and passes them to wasm-bindgen's `init`;
no `.wasm` file remains in the `.wgt`, so a **fresh install** is classified as a normal web app.
An update over the old package keeps the old app type, so the package must be uninstalled and
installed again (the app's data is lost). The fresh install's process no longer has the WASM
app flags and idles at 0% CPU instead of the lite runner's high CPU. The app's Quick Connect
timer, the D-pad preview and the TV layout are in the same build.

### 7a. Follow-up, 2026-12-10: what remained slow after the `.bin` install

The fresh `.bin` install no longer showed the lite-runner CPU behaviour, but the app still felt
sluggish, so the WASM-app classification was not the whole story. On the same TV:

- **Drawing is fine.** rAF on the sign-in screen: p50 16.7 ms, p95 16.8 ms. Ten D-pad presses on
  a detail page produced one 67 ms frame in 777 and none other over 40 ms.
- **Requests freeze the page.** The no-JSPI build takes the synchronous-XHR transport for every
  call outside task work. A deep-linked item boot painted in ~8 s because Home's five rail
  requests ran first; deferring them to the first Home visit (`home_deferred`) took the item to
  ~5 s. The optional detail rows (extras, similar, IMDb, trailers) are skipped on this build
  (`LEAN_FETCH`).
- **HEVC cannot be presented by the browser.** Direct play of the 4K HEVC/HDR file decoded
  (`readyState 4`, 3840×2160, clock advancing) but `drawImage` and `texImage2D` read all black,
  and `requestVideoFrameCallback` never fired. The web device profile now asks for H.264 at most
  1080p/8 Mbps, so the film is transcoded.
- **The transcode's first fragment is the long wait.** Jellyfin writes a progressive MP4 fragment
  per keyframe; on this file the first one arrives after ~10 s of media. TTFB measured 11.5 s
  (1080p/8 Mbps from 0), 11.9 s (720p/4 Mbps) and 16.5–30 s at 17:39, where ffmpeg's 1 GB probe
  over the network mount costs more. The server's ffmpeg starts immediately; the wait is the
  fragment and the probe, not client negotiation.
- **Prefetch removes the wait on the likely path.** The detail page negotiates its Play action,
  plays a hidden muted `<video>` until `canplay`, then pauses it. The real player opens the same
  URL and `PlaySessionId`; it reached the first frame in 0.8–2 s after the warm-up (9.6 s at
  11:30). A prefetch older than 60 s is dropped and the player retries once. A direct
  `#runefin://play/<id>` still pays the whole wait (35 s observed at 17:39) and now shows
  “Preparing video…”.

The real fix for 4K/HDR on this TV is AVPlay (the Tizen native player), as recommendation 4 above
says; the HTML5 path is now honest about its wait rather than pretending to be stuck.

### 7b. Native Tizen apps on a Samsung TV (spike, 2026-12-10)

The follow-up question was whether the native path could replace the browser, since native threads
would remove the blocking-XHR stalls and AVPlay would remove the transcode wait. The tooling
answer is narrower than "build a native `.tpk`":

- **Tizen Studio itself has native UI.** Tizen Studio 6.1 CLI installs, and the base SDK offers
  `TIZEN-9.0-NativeAppDevelopment-CLI` with EFL and the native toolchain. Native applications are
  UI applications built with EFL/Elementary (or DALi/NUI in .NET), not only services or video.
- **The Samsung TV SDK does not expose that path.** The TV extension repository
  (`https://download.tizen.org/sdk/extensions/tv_extensions`) contains 21 packages: the TV
  extension, its web-app development package, the web simulator, the emulator and tools. There is
  no `NativeAppDevelopment`, no native TV template and no .NET TV package. The TV app category
  Samsung supports is a packaged website.
- **A .NET app is the only store-accepted custom-native route.** Samsung accepts packaged
  websites and .NET apps written in C#; an app compiled from C++ has no place in the store. A
  .NET app may load a native library it ships: Flutter and KROMA's `react-native-tizen` do exactly
  that, and the native side draws with EFL. This is blocked on TVs before 2021 (Samsung refuses
  bundled native libraries there). KROMA measured a 1.2 s first frame for the native shell against
  2.1 s for the web version on a 2024 The Frame, with 50 fps and no focus-animation drops.
- **The toolchain is Ubuntu-shaped.** On this Arch host the native platform install stops on its
  host-dependency check (`python3.8`, `libpython3.8`, `libpng12`, `libjpeg-turbo8`, …), and Docker
  is not available here. A container or an Ubuntu host is required for Tizen Studio; KROMA avoids
  it for everything except the certificate.

The consequence for Runefin is architectural: a native TV app would be a **small .NET shell that
loads a native Rune library**, with the library creating an EFL `Elm_GLView`/`Evas_GL` surface for
wgpu and calling AVPlay for video. It is not a C++ `.tpk` of Rune, and it is a project: .NET host,
native ABI, EFL/GLES integration, AVPlay compositing and the store package. The browser path, by
contrast, is already installed and works; it just has the transport and video ceilings. The spike
therefore does not remove those ceilings cheaply — it says the only way past them is a .NET+`.so`
port, not a native rebuild of the existing web bundle. §7c reports the host/GL half of that port
running on the TV.

### 7c. The .NET shell spike, 2026-12-10: it runs

A minimal Tizen TV .NET app was built without Tizen Studio, signed with the Samsung Partner
certificate and run on the S90C (Tizen 9.0). It draws an ElmSharp label and creates a real EFL
GLView through P/Invoke.

- **Build.** `Tizen.NET.Sdk/1.2.1`, `TargetFramework=tizen80`, `TizenNetPackageVersion=12.0.0.18510`,
  `OutputType=Exe`; `dotnet build -c Release` writes `bin/Release/tizen80/<id>-<version>.tpk`.
  The manifest is `<profile name="tv"/>` + `<ui-application type="dotnet" exec="Spike.dll"
  hw-acceleration="on">`. Vetro's registry lists the installed app as `dotnet`/`uiapp`.
- **Signing.** The Apps2Samsung Samsung Partner `.p12` files are valid PKCS#12 but use
  indefinite-length ASN.1, which the `rn-tizen` signer rejects (`DER: an unsupported length`).
  `openssl pkcs12 -nodes` then `openssl pkcs12 -export` normalizes them; `rn-tizen install
  <tpk> --author ... --distributor ... --device <tv>:26201 --launch` signed with the
  DUID-listed Partner certificate and installed and launched in 3–6 s.
- **UI.** ElmSharp `Window` + `Label` draws on the TV. A raw `CoreUIApplication` + P/Invoke
  `elm_win_add` version did not open; the ElmSharp host does. So the .NET shell can host a UI.
- **GL.** P/Invoke `elm_glview_add(window.Handle)`, `elm_glview_init/resize/render_func_set`,
  `elm_win_resize_object_add`, `evas_object_resize/show` created the GLView; the status label
  reads “GL: callback installed”. `elm_glview_resize_object_add` does not exist (an
  `EntryPointNotFoundException` named it); the correct call is `elm_win_resize_object_add`.
- **Not yet.** A native Rust `cdylib` built for Tizen (the cross toolchain is not on this Arch
  host), AVPlay and its compositing, and any frame timing. The react-native-tizen runtime proves
  a native `.so` can be loaded by the same .NET shell and draw with EFL; this spike proves the
  host and GL surface side of that pair.

The consequence: the .NET host + native library route is real and installable on a 2023 Tizen 9
TV, not a paper design. The remaining cost is the Tizen 6.0 cross build, the EFL/GLES ABI, AVPlay
and packaging. It is a project, but the host and the surface are no longer unknowns.

## 8. Reproduce

```sh
packaging/tizen/build.sh --out /tmp/runefin-tizen            # unsigned wgt
packaging/tizen/build.sh --sign <profile> --out target/tizen # signed wgt
unzip -l /tmp/runefin-tizen/Runefin.wgt
```

The default web/native builds are unchanged: `runefin-web`'s `jspi` feature is on by default,
so `scripts/web-build.sh` still produces the JSPI bundle for browsers, and the native build
does not enable it.

The measurements used the same harnesses as reports 34/35: headless Firefox 161 at 1366×768
(interaction) and 1920×1080 (Tizen layout), the real account on
`https://<server>`, the app's config seeded into `localStorage`, and an in-page
`requestAnimationFrame` recorder for content, canvas and gaps.
