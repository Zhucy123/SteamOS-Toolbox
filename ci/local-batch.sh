#!/usr/bin/env bash
# Local x86-64 user-space checks. No workflow dispatch, sudo or device access.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $(id -u) == 0 || $(uname -sm) != 'Linux x86_64' ]]; then
    echo 'Use an ordinary Linux x86_64 test account.' >&2
    exit 2
fi
for script in ci/*.sh; do bash -n "$script"; done
cargo fmt --check
cargo test --locked --no-default-features
cargo test --locked --release
cargo build --locked --release
if [[ -x /usr/bin/systemctl ]]; then
    cargo test --locked --release --lib offline_systemctl_observes_disabled_then_missing_then_disabled -- --ignored
else
    echo 'SKIP offline user-unit file check (need systemctl)'
fi

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
bin=$(realpath "${CARGO_TARGET_DIR:-target}/release")
tool="$bin/steamos-toolbox"
if [[ -n ${TOOLBOX_ASKLINK_PACKAGE:-} ]]; then
    export TOOLBOX_ASKLINK_PACKAGE
    TOOLBOX_ASKLINK_PACKAGE=$(realpath -- "$TOOLBOX_ASKLINK_PACKAGE")
    cargo test --locked --release asklink_ -- --ignored
else
    echo 'SKIP AskLink vendor archive (set TOOLBOX_ASKLINK_PACKAGE)'
fi
if [[ -n ${TOOLBOX_CLOVER_ZIP:-} ]]; then
    bash ci/clover-upstream-smoke.sh "$tool" "$TOOLBOX_CLOVER_ZIP"
else
    echo 'SKIP Clover vendor archive (set TOOLBOX_CLOVER_ZIP)'
fi
bash ci/decky-state-smoke.sh "$tool"
if [[ -n ${TOOLBOX_ZRAM_GENERATOR:-} ]]; then
    bash ci/zram-generator-smoke.sh "$bin/steamos-toolbox-admin" "$TOOLBOX_ZRAM_GENERATOR"
else
    echo 'SKIP isolated zram unit generation (set TOOLBOX_ZRAM_GENERATOR)'
fi
if command -v mkfs.vfat >/dev/null && command -v fsck.vfat >/dev/null; then
    bash ci/esp-image-smoke.sh "$tool"
else
    echo 'SKIP regular ESP image tests (need dosfstools)'
fi
if command -v mkntfs >/dev/null && command -v ntfsfix >/dev/null && command -v blkid >/dev/null; then
    cargo test --locked --no-default-features --lib real_ntfs_image_dirty_bit_mirror_and_read_only_descriptor -- --ignored
    bash ci/ntfs-boot-image-smoke.sh "$tool"
else
    echo 'SKIP regular NTFS image tests (need mkntfs, ntfsfix and blkid)'
fi

export HOME="$work/home" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data"
mkdir -m 700 "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"
version=$("$tool" --version)
version=${version#SteamOS Toolbox }
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-beta\.[0-9]+$ ]]
pkg=steamos-toolbox-"$version"-linux-x86_64
stage="$work/$pkg"
mkdir "$stage"
install -m 755 "$tool" "$bin/steamos-toolbox-admin" "$stage/"
ln -s steamos-toolbox "$stage/steamdeck-toolbox"
ln -s steamos-toolbox "$stage/clover-settings"
cp README.md ROADMAP.md FEATURES.md PARITY.md COMPATIBILITY.md TEST-PLAN.md LICENSE "$stage/"
cp -r licenses "$stage/"
tar --format=ustar -C "$work" -czf "$work/$pkg.tar.gz" "$pkg"
(cd "$work"; sha256sum "$pkg.tar.gz" > "$pkg.tar.gz.sha256"; sha256sum -c "$pkg.tar.gz.sha256")
mkdir "$work/out"
tar -C "$work/out" -xzf "$work/$pkg.tar.gz"
app="$work/out/$pkg"
"$app/steamdeck-toolbox" --version
"$app/steamos-toolbox" --inspect system --en
bash ci/release-verify-smoke.sh "$app/steamos-toolbox" "$work/$pkg.tar.gz"
bash ci/signed-update-https-smoke.sh "$app/steamos-toolbox" "$work/$pkg.tar.gz"
if [[ -n ${DISPLAY:-} ]] && command -v xwininfo >/dev/null; then
    check_window() (
        SLINT_BACKEND=winit-software WINIT_UNIX_BACKEND=x11 "$app/$1" &
        pid=$!
        trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
        for _ in {1..100}; do
            kill -0 "$pid" || return 1
            if xwininfo -name "$2" 2>/dev/null | grep -F "Map State: IsViewable" >/dev/null; then
                echo "Visible window found: $2"
                return 0
            fi
            sleep 0.15
        done
        echo "No window found for $1" >&2
        return 1
    )
    check_window steamos-toolbox "SteamOS Toolbox"
    check_window clover-settings "SteamOS Toolbox - Clover Settings"
else
    echo 'SKIP X11 windows (use a clean X11 test display and xwininfo)'
fi
echo 'Local batch complete. Review SKIP lines. No VM or hardware acceptance implied.'
