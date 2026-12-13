#!/usr/bin/env bash
# Refresh the single local desktop build. Release archives are built separately.
set -euo pipefail
cd "$(dirname "$0")/.."
if ! command -v cargo >/dev/null && [[ -x target/devtools/cargo/bin/cargo && -f target/env ]]; then
    source target/env
fi
cargo build --release --locked --bin steamos-toolbox
bin="${CARGO_TARGET_DIR:-target}${CARGO_BUILD_TARGET:+/$CARGO_BUILD_TARGET}/release/steamos-toolbox"
"$bin" --version

[[ ! -L dist && ! -L dist/licenses ]]
mkdir -p dist/licenses
# Replace files by rename so a running copy can finish using its old executable.
tmp=$(mktemp dist/.build.XXXXXXXX)
trap 'rm -f -- "$tmp"' EXIT
if ! cmp -s "$bin" dist/steamos-toolbox; then
    install -m755 "$bin" "$tmp"
    mv -fT "$tmp" dist/steamos-toolbox
fi
for entry in steamdeck-toolbox clover-settings; do
    ln -sfnT steamos-toolbox "dist/$entry"
done
bash ci/package-readme.sh >"$tmp"
chmod 644 "$tmp"
mv -fT "$tmp" dist/README.md
for file in ROADMAP.md FEATURES.md PROGRESS.md PARITY.md COMPATIBILITY.md TEST-PLAN.md LICENSE licenses/*; do
    install -m644 "$file" "$tmp"
    mv -fT "$tmp" "dist/$file"
done
(cd dist && sha256sum steamos-toolbox) >"$tmp"
mv -fT "$tmp" dist/SHA256SUMS
(cd dist && sha256sum --strict -c SHA256SUMS)
