#!/usr/bin/env bash
# Fails when the browser bundle grows past its budget. The wasm is the whole client: a new
# dependency or an accidental native crate shows up here before it reaches a page.
#
#   scripts/web-size.sh target/web/runefin_web_bg.wasm
#
# Budgets are the 2026-12-19 shipping bundle (22.9 MB raw, 9.2 MB gzip) with about 8% headroom.
set -euo pipefail
wasm=${1:?usage: scripts/web-size.sh path/to/app_bg.wasm}
raw_max=${RAW_MAX:-24800000}
gzip_max=${GZIP_MAX:-9950000}
raw=$(stat -c %s "$wasm")
gzip=$(gzip -9 -c "$wasm" | wc -c)
printf 'wasm %s: %s bytes raw, %s bytes gzip\n' "$wasm" "$raw" "$gzip"
status=0
if (( raw > raw_max )); then
    printf 'over the %s byte raw budget by %s bytes\n' "$raw_max" "$((raw - raw_max))" >&2
    status=1
fi
if (( gzip > gzip_max )); then
    printf 'over the %s byte gzip budget by %s bytes\n' "$gzip_max" "$((gzip - gzip_max))" >&2
    status=1
fi
exit "$status"
