#!/usr/bin/env bash
# Xvfb smoke/interaction tests. No real installations or system-setting writes.
set -euo pipefail
cd "$(dirname "$0")/.."
python=${PYTHON:-python3}
export PYTHONDONTWRITEBYTECODE=1
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
"$python" classic/extract.py "$stage/view.py" "$@"
cp classic/{app,backend,routes,test_classic}.py "$stage/"
cargo test --release --locked --no-default-features --lib classic_
cargo test --release --locked --no-default-features --bin steamos-toolbox-classic
cargo build --release --locked --no-default-features --bin steamos-toolbox-classic
bin="${CARGO_TARGET_DIR:-target}${CARGO_BUILD_TARGET:+/$CARGO_BUILD_TARGET}/release/steamos-toolbox-classic"
install -m755 "$bin" "$stage/"
mkdir -m700 "$stage/home" "$stage/run"
export HOME="$stage/home" XDG_RUNTIME_DIR="$stage/run"
export XDG_CONFIG_HOME="$HOME/.config" XDG_CACHE_HOME="$HOME/.cache"
xvfb-run -a -s '-screen 0 1280x800x24' "$python" "$stage/test_classic.py"
