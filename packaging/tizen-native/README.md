# Tizen native Phase 0 probe

Status: **builds for arm and aarch64; not yet run on the TV.** This is the go/no-go probe from
`docs/design-tizen-native.md`: it asks whether a wgpu surface can render into the Wayland surface
behind an ElmSharp window.

The probe has three parts:

- `native/` — a Tizen shared library that gets the `wl_display` and `wl_surface` behind the
  host's `Evas_Object*` (`ecore_evas_object_ecore_evas_get` → `Ecore_Wl2_Window`). The Tizen 6.0
  iot-headed rootstrap has the headers but not `libecore_wl2`, so the symbols are resolved with
  `dlopen` (with a v1 Ecore Wayland fallback).
- `wgpu/` — a Rust `cdylib` that creates a wgpu 30 GLES surface from those two pointers, clears
  it once, and exports the error text for the host to display.
- `host/` — a .NET Tizen TV app (ElmSharp) that calls the C probe, then wgpu, and shows a label
  only on failure.

On success the screen is the wgpu clear colour (blue). On failure the label shows the code or the
wgpu error.

## Toolchain

The Tizen native SDK is not installable on this Arch host; it is used from a disposable Ubuntu
20.04 `bubblewrap` rootfs. The exact setup is in
`docs/research/37-tizen-native-phase0-2026-12-13.md`. It needs:

- Tizen Studio 6.1 with `IOT-Headed-6.0-NativeAppDevelopment-CLI` and
  `NativeToolchain-Gcc-9.2`/`14.2`.
- Rust targets `armv7-unknown-linux-gnueabi` and `aarch64-unknown-linux-gnu`.
- .NET 8 with `Tizen.NET.Sdk/1.2.1` and TizenFX `12.0.0.18510` for the host.

The build is split because the Tizen CLI and cargo/dotnet do not live in the same environment:

```sh
# 1. Where `tizen` is (inside the SDK or its chroot), with the repository visible:
TIZEN_HOME=/home/tizen/tizen-studio \
JAVA_HOME=/home/tizen/tizen-studio/jdk \
PATH=/home/tizen/tizen-studio/jdk/bin:/home/tizen/tizen-studio/tools/ide/bin:$PATH \
  packaging/tizen-native/build.sh native arm

# 2. On the host, pointing at the same extracted SDK root:
TIZEN_HOME=/path/to/tizen-studio \
DOTNET=/path/to/dotnet \
  packaging/tizen-native/build.sh app arm
```

Repeat with `aarch64` for a 64-bit TV. `out/` receives
`librunefin_tizen-<arch>.so`, `libwgpu_probe-<arch>.so` and the final
`org.runefin.probe-<arch>.tpk`.

## Install

Read the TV's architecture from the `capability:` sdb service (the react-native-tizen CLI's
`readCapabilities` is the ready-made client), then sign and install the matching tpk:

```sh
rn-tizen install packaging/tizen-native/out/org.runefin.probe-arm.tpk \
  --device <tv>:26201 --author <author.p12> --distributor <distributor.p12> --launch
```

`rn-tizen install` re-signs the package; the `.tpk` from `dotnet build` is signed with a default
certificate that no retail TV accepts. The Samsung distributor certificate must list the TV's
DUID.

## What the probe tells us

- **Blue:** wgpu acquired the Evas window's `wl_surface`; Phase 0 passes. The next step is the
  Tizen arm in Rune's embedded host.
- **A label with a code:** the C probe could not find the Ecore Wayland ABI, or wgpu refused the
  surface; the label names the failure. The note lists the fallbacks (ELM `GLView`, a
  `wl_subsurface`, an alpha window with a transparent Evas canvas).
- **Black with no label:** wgpu rendered, but the Evas canvas overwrote the buffer; that is a
  compositing problem, not a wgpu problem.

## Gotchas

- The Tizen Studio CLI installer's GUI phase ended after `Initializing finished`; its
  `tizen-sdk.zip` was unzipped by hand and `sdk.info` written with the install, data and JDK paths.
- The `SharedLibrary` template creator throws an NPE after writing the source and
  `project_def.prop`; `tizen build-native` still works.
- `Ecore_Wl2.h` includes `<wayland-client.h>`, which the rootstrap does not ship; the C probe
  declares the four `ecore_wl2_*` symbols itself.
- wgpu 30's GLES/Wayland path needs the `wl_display` as the instance's display handle, and the
  wrapper must be `Send + Sync`. `get_current_texture` returns a `CurrentSurfaceTexture` enum;
  present with `queue.present(frame)`.
