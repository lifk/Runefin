#!/usr/bin/env bash
# Builds the browser bundle: Rune's web build plus Runefin's own page, which starts the app
# through its JSPI entry (see crates/runefin-web/web/index.html).
#
#   scripts/web-build.sh [--out DIR] [--opt] [--names] [--dev] [--watch]
#
# Rune's checkout is $RUNE_DIR, or ../rune beside this repository.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
rune_dir=${RUNE_DIR:-$(cd "$root/.." && pwd)/rune}
out=$root/target/web
watch=false
args=()
while (($#)); do
    case "$1" in
        --out) out=${2:?--out needs a directory}; shift 2 ;;
        --watch) watch=true; args+=("$1"); shift ;;
        -h|--help)
            sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
            exit 0 ;;
        *) args+=("$1"); shift ;;
    esac
done
if [[ ! -f $rune_dir/scripts/web-build.sh ]]; then
    echo "no Rune checkout at $rune_dir; set RUNE_DIR to one" >&2
    exit 2
fi
# --no-html: Rune's generated page would not call the app's entry; ours does.
"$rune_dir/scripts/web-build.sh" runefin-web "${args[@]}" --out "$out" --no-html
python3 - "$root/crates/runefin-web/web/index.html" "$out/index.html" "$watch" <<'PY'
import pathlib, sys

template = pathlib.Path(sys.argv[1]).read_text()
out = pathlib.Path(sys.argv[2])
watch = sys.argv[3] == "true"
if watch:
    template = template.replace(
        "import init, { start, start_plain } from './app.js';\n"
        "try {\n"
        "    await init();",
        "const v = Date.now();\n"
        "const { default: init, start, start_plain } = await import('./app.js?v=' + v);\n"
        "try {\n"
        "    await init({ module_or_path: './app_bg.wasm?v=' + v });",
    )
    template = template.replace(
        "<script type=\"module\">",
        "<script src=\"reload.js\"></script>\n<script type=\"module\">",
        1,
    )
else:
    # The assets are served with a long cache; the page is not. Naming them by content means a
    # new build is fetched on the next load instead of an hour later from the old cache entry.
    wasm = out.parent / "app_bg.wasm"
    if wasm.is_file():
        import hashlib
        digest = hashlib.sha256(wasm.read_bytes()).hexdigest()[:10]
        template = template.replace(
            "from './app.js'",
            f"from './app.js?v={digest}'",
        )
        template = template.replace(
            "await init();",
            f"await init({{ module_or_path: './app_bg.wasm?v={digest}' }});",
        )
out.write_text(template)
print(f"page: {out}")
PY
# The build also writes the brotli copies a static host can send as-is; web-serve.py prefers
# them (18 MB of wasm is 6.76 MB gzipped and 4.95 MB brotli).
if command -v brotli >/dev/null; then
    for asset in app_bg.wasm app.js Inter-Regular.ttf Inter-Medium.ttf Inter-SemiBold.ttf; do
        if [[ -f $out/$asset ]]; then
            brotli -q 11 -f -o "$out/$asset.br" "$out/$asset"
            printf '%s brotli: %s bytes\n' "$asset" "$(stat -c %s "$out/$asset.br")"
        fi
    done
fi
