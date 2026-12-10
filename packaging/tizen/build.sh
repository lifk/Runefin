#!/usr/bin/env bash
# Builds a Tizen TV package from the browser bundle. The Tizen build is the no-JSPI one: Tizen 9's
# Chromium M120 has neither WebAssembly.promising nor the exnref exception handling that the JSPI
# glue needs. Requests then use the browser's blocking XHR path; see README.md.
#
#   packaging/tizen/build.sh [--out DIR] [--sign PROFILE]
#
# --sign PROFILE   sign with a Tizen certificate profile created in Tizen Studio's Certificate
#                  Manager. Without it the script writes an unsigned .wgt for inspection; a TV
#                  will not install that one.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
out=$root/target/tizen
profile=
while (($#)); do
    case "$1" in
        --out) out=${2:?--out needs a directory}; shift 2 ;;
        --sign) profile=${2:?--sign needs a certificate profile}; shift 2 ;;
        -h|--help) sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done
version=$(python3 -c 'import tomllib,sys; print(tomllib.load(open(sys.argv[1],"rb"))["workspace"]["package"]["version"])' "$root/Cargo.toml")
www=$out/www
rm -rf "$www"
rm -f "$out"/*.wgt
mkdir -p "$www"

# The no-default-features build turns off runefin-web's jspi feature; the wasm then uses only
# features Chromium M120 has. (The default browser build keeps JSPI.)
"$root/scripts/web-build.sh" --no-default-features --out "$www"

# Tizen launches a package that contains a .wasm file through litewebappservice, its WASM app
# runtime: the page gets audio-only HTML5 video and a slower engine. A normal web app package
# must not carry a .wasm file, so the Tizen copy is app_bg.bin and the page passes its bytes to
# wasm-bindgen's init. The browser build keeps app_bg.wasm.
mv "$www/app_bg.wasm" "$www/app_bg.bin"
rm -f "$www/app_bg.wasm.br" "$www/app_bg.wasm.d.ts"

cp "$root/packaging/tizen/tizen.js" "$www/tizen.js"
cp "$root/packaging/tizen/icon.png" "$www/icon.png"
sed "s/@VERSION@/$version/" "$root/packaging/tizen/config.xml" > "$www/config.xml"

# Load the Tizen shim before the app module, and keep the rest of the page exactly as built.
python3 - "$www/index.html" <<'PY'
import pathlib, re, sys
page = pathlib.Path(sys.argv[1])
text = page.read_text()
# A wgt is loaded from a local origin. Keep the build's content hash out of the module and wasm
# URLs: a query string on a packaged file is not a cache key there and can miss the file.
text = re.sub(r"app\.js\?v=[0-9a-f]+", "app.js", text)
text = re.sub(r"app_bg\.wasm\?v=[0-9a-f]+", "app_bg.bin", text)
text = text.replace(
    "await init({ module_or_path: './app_bg.bin' });",
    "const wasmBytes = await (await fetch('./app_bg.bin')).arrayBuffer();\n    await init(wasmBytes);",
)
shim = '<script src="tizen.js"></script>\n'
if shim not in text:
    text = text.replace('<script type="module">', shim + '<script type="module">', 1)
page.write_text(text)
PY

# A wgt is the app root zipped: no enclosing directory. The .br copies and TypeScript
# declarations are development artifacts and would only make the package larger.
if command -v tizen >/dev/null; then
    (
        cd "$www"
        tizen build-web -e ".*" -e "*.br" -e "*.ts" -e "*.d.ts" -e "README.md"
        if [[ -n $profile ]]; then
            tizen package -t wgt -s "$profile" -o "$out" -- .buildResult
        else
            tizen package -t wgt -o "$out" -- .buildResult || {
                echo "tizen package needs a certificate profile; run again with --sign PROFILE" >&2
                exit 1
            }
        fi
    )
else
    python3 - "$www" "$out/Runefin.wgt" <<'PY'
import pathlib, sys, zipfile
root = pathlib.Path(sys.argv[1])
out = pathlib.Path(sys.argv[2])
skip = {".br", ".d.ts", ".ts"}
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
    for path in sorted(root.rglob("*")):
        if path.is_file() and path.suffix not in skip and path.name != "README.md":
            archive.write(path, path.relative_to(root).as_posix())
PY
    echo "tizen CLI not found: wrote an unsigned $out/Runefin.wgt (not installable)" >&2
    echo "install Tizen Studio with TV Extension 9.0 and rerun with --sign PROFILE" >&2
fi

wgt=$(find "$out" -maxdepth 1 -name '*.wgt' -printf '%p\n' | head -1)
if [[ -n $wgt ]]; then
    printf 'package: %s (%s bytes)\n' "$wgt" "$(stat -c %s "$wgt")"
fi
