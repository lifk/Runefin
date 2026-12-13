#!/usr/bin/env python3
"""Add the native libraries to the .NET shell's `.tpk`.

A Tizen .NET app loads its bundled libraries from `lib/`; `Tizen.NET.Sdk` does not copy an
arbitrary `lib/` folder into the package, so this rewrites the built `.tpk` with the C surface
probe and the wgpu probe. Re-sign the result (`rn-tizen install`, or Tizen Studio) before
installing: the added files are not covered by the build's default signature.
"""

from __future__ import annotations

import argparse
import pathlib
import stat
import zipfile


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tpk", required=True, type=pathlib.Path, help="the .tpk built by dotnet")
    parser.add_argument("--arch", required=True, choices=("arm", "aarch64"))
    parser.add_argument("--c-lib", required=True, type=pathlib.Path, help="librunefin_tizen.so")
    parser.add_argument("--wgpu-lib", required=True, type=pathlib.Path, help="libwgpu_probe.so")
    parser.add_argument("--out", type=pathlib.Path, help="output .tpk (default beside the input)")
    args = parser.parse_args()

    for path in (args.tpk, args.c_lib, args.wgpu_lib):
        if not path.is_file():
            parser.error(f"no such file: {path}")

    out = args.out or args.tpk.with_name(f"{args.tpk.stem}-{args.arch}.tpk")
    libraries = {
        "lib/librunefin_tizen.so": args.c_lib.read_bytes(),
        "lib/libwgpu_probe.so": args.wgpu_lib.read_bytes(),
    }

    with zipfile.ZipFile(args.tpk) as source, zipfile.ZipFile(
        out, "w", zipfile.ZIP_DEFLATED, compresslevel=9
    ) as target:
        for item in source.infolist():
            if item.filename in libraries or item.filename == "lib/":
                continue
            target.writestr(item, source.read(item.filename))
        directory = zipfile.ZipInfo("lib/")
        directory.external_attr = (stat.S_IFDIR | 0o755) << 16
        target.writestr(directory, b"")
        for name, data in libraries.items():
            info = zipfile.ZipInfo(name)
            info.external_attr = (stat.S_IFREG | 0o755) << 16
            target.writestr(info, data)

    print(out)


if __name__ == "__main__":
    main()
