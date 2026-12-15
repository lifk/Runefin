#!/usr/bin/env bash
# Everything that must pass before a commit. Run from anywhere.
set -euo pipefail
cd "$(dirname "$0")/.."

scripts/guardrails.sh
python3 -c "compile(open('scripts/steam-install.py').read(), 'scripts/steam-install.py', 'exec')"
python3 -c "compile(open('packaging/decky/runefin/main.py').read(), 'packaging/decky/runefin/main.py', 'exec')"
python3 -c "compile(open('packaging/tizen-native/package_app.py').read(), 'packaging/tizen-native/package_app.py', 'exec')"
for script in packaging/modes/*.sh packaging/modes/runefin-mode packaging/tizen-native/*.sh; do bash -n "$script"; done
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p jellyfin-api
cargo test -p seerr-api
cargo test -p runefin -- --test-threads=1
cargo test -p runefin-tizen
# The shipped artifact: a scene or fixture behind cfg(debug_assertions) compiles in tests and
# fails here, and only here, before release.
cargo build --release -p runefin
