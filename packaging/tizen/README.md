# Runefin on Samsung Tizen 9

A `.wgt` web application for Tizen 9.0 TVs (Chromium M120). The app is the same wasm
bundle the browser build uses, with one compile-time difference: **JSPI is off**. Tizen 9's
Chromium has neither `WebAssembly.promising` nor the `exnref` exception handling that
wasm-bindgen's JSPI glue emits, so the Tizen build uses `runefin-web`'s non-JSPI entry and the
app's blocking `XMLHttpRequest` transport.

## Build

Prerequisites:

- Tizen Studio with the **TV Extension 9.0** package (for `tizen`, `sdb` and the TV templates).
- A Tizen author certificate (and, on a TV, a Samsung distributor certificate) created in
  Tizen Studio's Certificate Manager. The profile name is what `--sign` takes.
- A Rune checkout at `../rune` (or `RUNE_DIR`) and the matching `wasm-bindgen-cli`, as for the
  normal `scripts/web-build.sh`.

```sh
packaging/tizen/build.sh --sign <certificate-profile> --out target/tizen
```

Without the `tizen` CLI the script still builds the bundle and writes an **unsigned**
`Runefin.wgt` for inspection; a TV will not install that one. The package is the app root
zipped (no enclosing directory), about 7.6 MB with the wasm deflated. The `.br` copies are
left out: a local package is not served over HTTP.

## Install on the TV

1. Enable **Developer mode** on the TV (Apps → 12345) and set the PC's IP.
2. Connect: `sdb connect <tv-ip>` and check with `sdb devices`.
3. Allow the certificate on the TV:
   `tizen install-permit -t <device-name>` (or Device Manager → Permit to install applications).
4. Install: `tizen install -n Runefin.wgt -t <device-name>`.

The app appears in the Apps panel as **Runefin**. Signing with a Samsung certificate is
required by Samsung's TV installation policy; a plain Tizen certificate is not enough on a
retail set. Alternatively, the unsigned `.wgt` can be signed and installed with the
Apps2Samsung CLI (`apps2samsung-cli install Runefin.wgt --tv <ip> --launch`), using the
Samsung certificate whose distributor profile lists the TV's DUID. That is the path used on
the S93CA; Tizen Studio is only needed for the `tizen` CLI route.

## Why the wasm is named `app_bg.bin`

Tizen classifies a `.wgt` that contains a `.wasm` file as a **WASM app** and launches it through
`litewebappservice`, a lighter runtime. On the S93CA that runtime played HTML5 video as audio
only, and the UI was slow. The Tizen build therefore writes the module as `app_bg.bin` and the
page passes its bytes to wasm-bindgen's `init`, leaving no `.wasm` file in the package; a fresh
install is then a normal web app. The fresh install drops the WASM-app flags; the remaining
slowness is the blocking XHR transport, not the lite runner (`docs/research/36` §7a). A reinstall
over the old package keeps the old app type, so uninstall it first (the app's data is lost). The
browser build still ships `app_bg.wasm`.

## What works

- Browsing, search, detail pages, series/episodes, collections, playlists, history and resume.
- Playback through the HTML5 `<video>` element: direct-played H.264/AAC, and Jellyfin's
  progressive MP4 transcode. Text subtitles are drawn by the app.
- The remote: arrows, Enter and Back are automatic; `tizen.js` maps Back to Escape and the
  media keys (play/pause, rewind, fast-forward) to the app's keyboard. Back is the app's own
  Back on every screen; the remote's Exit key (10182) leaves the app. A fresh install starts
  in the TV layout (`ui_mode = "big-screen"`).
- The Home snapshot, session, history and preferences persist in `localStorage` across app
  launches.

## Known limits and things to verify on the device

- **The UI blocks during API requests.** Without JSPI every request is a synchronous XHR on the
  main thread. On the S93CA the first Home load showed 0.5–1.1 s frozen frames, the same with
  images blocked; a slow or remote server makes it worse. The Home snapshot, a seeded detail
  page, `LEAN_FETCH` (no optional detail rows) and the deferred Home rails hide much of it, but
  this is still the main reason a Tizen build is not as smooth as the desktop browser build.
- **WebGL2.** Confirmed on the S93CA (Mali-G51, Chromium 120); Rune draws through WebGL2.
- **4K/HDR/DRM need AVPlay.** The web `<video>` path is SDR and may be limited to 1080p; the app
  asks Jellyfin for a 1080p H.264/AAC transcode. AVPlay integration would be a separate player
  backend.
- **Downloads** use OPFS and a streaming `response.body`; Tizen 9's published feature table does
  not list `ReadableStream`, so the no-JSPI build hides the Download action rather than offering
  one that cannot finish. Browse/playback are unaffected.
- **CORS**: Jellyfin must allow the packaged app's origin (the server's
  `Access-Control-Allow-Origin: *` does). The app can only sign in to a server that allows it.
- **Mixed content**: a `https://` server is the tested path. A plain `http://` LAN server may be
  blocked by the TV's mixed-content policy; prefer TLS.
- **Signing/installation policy** differs by firmware. If a build is refused with a certificate
  error, rebuild with a Samsung certificate and re-run `install-permit`.
- **First start** compiles the 18 MB wasm on the TV's CPU. It is local, not downloaded, but the
  first launch is slower than later ones; the browser's wasm code cache is not guaranteed.

## Native `.tpk`?

A C++ native `.tpk` is not a Samsung TV app category: the TV SDK ships web app development
only, and the store accepts packaged websites and .NET apps. A .NET app may load a native
library, and a spike on the S93CA built, signed and ran a .NET shell with an ElmSharp UI and
an EFL `GLView` (`docs/research/36-tizen-9-packaging-2026-12-08.md` §7c). That is the shape of
a future native target, designed in `docs/design-tizen-native.md`; it is proposed, not shipped.
Until it passes its Phase 0 (a wgpu surface on the TV's GLView), this web build is the Tizen
answer.
