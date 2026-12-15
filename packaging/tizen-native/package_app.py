#!/usr/bin/env python3
"""Add the native libraries to the .NET Runefin shell's `.tpk`.

The shell loads the C surface probe as `librunefin_surface.so` and the Rust app as
`librunefin_tizen.so` from the package's `lib/`. Re-sign the result before installing
(`rn-tizen install`, or Tizen Studio); the default dotnet signature does not cover the added
libraries and no retail TV accepts it.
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
    parser.add_argument("--surface-lib", required=True, type=pathlib.Path, help="C surface probe .so")
    parser.add_argument("--runefin-lib", required=True, type=pathlib.Path, help="Rust cdylib .so")
    parser.add_argument("--out", type=pathlib.Path, help="output .tpk")
    args = parser.parse_args()

    for path in (args.tpk, args.surface_lib, args.runefin_lib):
        if not path.is_file():
            parser.error(f"no such file: {path}")

    out = args.out or args.tpk.with_name(f"{args.tpk.stem}-{args.arch}.tpk")
    libraries = {
        "lib/librunefin_surface.so": args.surface_lib.read_bytes(),
        "lib/librunefin_tizen.so": args.runefin_lib.read_bytes(),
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
