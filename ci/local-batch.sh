#!/usr/bin/env bash
# Local x86-64 user-space checks. No workflow dispatch, sudo or device access.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $(id -u) == 0 || $(uname -sm) != 'Linux x86_64' ]]; then
    echo 'Use an ordinary Linux x86_64 test account.' >&2
    exit 2
fi
handoff=
source_tree() {
    git diff --quiet -- && [[ -z $(git ls-files --others --exclude-standard) ]] || {
        echo "For handoff, commit or stage all source changes first." >&2
        return 1
    }
    git write-tree
}
if (( $# )); then
    if [[ $# != 2 || $1 != --handoff || $2 != /* || -e $2 || -L $2 ]]; then
        echo 'Usage: bash ci/local-batch.sh [--handoff /new/absolute/directory]' >&2
        exit 2
    fi
    handoff=$2
    tree=$(source_tree)
    compiler=$(rustc --version)
    command -v readelf >/dev/null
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
target_dir=${CARGO_TARGET_DIR:-target}
case ${CARGO_BUILD_TARGET:-} in
    '') ;;
    x86_64-unknown-linux-gnu) target_dir=$target_dir/$CARGO_BUILD_TARGET ;;
    *) echo 'Local batch packages only x86_64-unknown-linux-gnu.' >&2; exit 2 ;;
esac
bin=$(realpath "$target_dir/release")
if [[ -n $handoff || -n ${TOOLBOX_JAMMY_ROOT:-} ]]; then
    bash ci/check-glibc.sh "$bin"
fi
if [[ -n ${TOOLBOX_JAMMY_ROOT:-} ]]; then
    jammy_args=("$TOOLBOX_JAMMY_ROOT" "$bin")
    if [[ ${TOOLBOX_JAMMY_GUI_LIBS:-0} == 1 ]]; then jammy_args+=(--gui-libs); fi
    bash ci/jammy-cli-smoke.sh "${jammy_args[@]}"
else
    echo 'SKIP Ubuntu 22.04 CLI runtime (set TOOLBOX_JAMMY_ROOT to verified Ubuntu Base)'
fi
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
mkdir -m 755 "$stage" "$stage/licenses"
install -m 755 "$tool" "$bin/steamos-toolbox-admin" "$stage/"
ln -s steamos-toolbox "$stage/steamdeck-toolbox"
ln -s steamos-toolbox "$stage/clover-settings"
install -m 644 README.md ROADMAP.md FEATURES.md PARITY.md COMPATIBILITY.md TEST-PLAN.md LICENSE "$stage/"
install -m 644 licenses/LicenseRef-Slint-Royalty-free-2.0.md licenses/OFL-Toolbox-UI-SC.txt "$stage/licenses/"
# Normalize metadata without claiming independently reproducible Rust builds.
pack() {
    LC_ALL=C tar --format=ustar --sort=name --owner=0 --group=0 --numeric-owner \
        --mtime=@0 -C "$work" -cf - "$pkg" | gzip -n
}
pack >"$work/$pkg.tar.gz"
if [[ -n $handoff ]]; then pack | cmp "$work/$pkg.tar.gz" -; fi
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
if [[ -n $handoff ]]; then
    [[ $(source_tree) == "$tree" ]] || { echo 'Sources changed during testing.' >&2; exit 1; }
    "$tool" --prepare-release-manifest "$work/$pkg.tar.gz" >"$work/release.manifest"
    {
        printf 'UNSIGNED PRIVATE CANDIDATE\nversion=%s\ngit_tree=%s\ncompiler=%s\n' "$version" "$tree" "$compiler"
        printf 'cargo_lock_sha256=%s\n' "$(sha256sum Cargo.lock | cut -d' ' -f1)"
        printf 'command=bash ci/local-batch.sh --handoff OUTPUT\n'
        for executable in steamos-toolbox steamos-toolbox-admin; do
            file="$app/$executable"
            printf '%s_sha256=%s\n' "$executable" "$(sha256sum "$file" | cut -d' ' -f1)"
            LC_ALL=C readelf -d "$file" | awk '/NEEDED/{print $NF}'
            LC_ALL=C readelf -V "$file" | grep -oE 'GLIBC_[0-9.]+' | sort -Vu | tail -1
        done
        printf 'No project key or signature. Verify origin separately. No SteamOS hardware acceptance.\n'
    } > "$work/build-info.txt"
    (cd "$work"; sha256sum "$pkg.tar.gz" release.manifest build-info.txt > SHA256SUMS)
    # Publish only these four files. Never include test keys, the test feed or HOME.
    python3 ci/publish-handoff.py "$work" "$pkg.tar.gz" "$handoff"
    (cd "$handoff"; sha256sum --strict -c SHA256SUMS)
    echo "Unsigned candidate saved to $handoff"
fi
echo 'Local batch complete. Review SKIP lines. No VM or hardware acceptance implied.'
