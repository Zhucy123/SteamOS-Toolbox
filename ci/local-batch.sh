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
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
record() {
    printf '%s\t%s\t%s\n' "$1" "$2" "$3" >> "$work/checks.tsv"
}
for script in ci/*.sh; do bash -n "$script"; done
cargo fmt --check
record lint PASS 'Shell syntax and Rust format'
PYTHONDONTWRITEBYTECODE=1 python3 ci/test_publish_handoff.py
record handoff-evidence-test PASS 'Evidence validation and atomic publication fixtures'
cargo test --locked --no-default-features
record no-default-tests PASS 'Cargo suite; ignored cases are not included'
cargo test --locked --release
record release-tests PASS 'Cargo suite including software rendering; ignored cases are not included'
cargo build --locked --release
if [[ -x /usr/bin/systemctl ]]; then
    cargo test --locked --release --lib offline_systemctl_observes_disabled_then_missing_then_disabled -- --ignored
    record decky-unit PASS 'Offline user unit fixture'
else
    record decky-unit SKIPPED 'systemctl unavailable'
    echo 'SKIP offline user-unit file check (need systemctl)'
fi

target_dir=${CARGO_TARGET_DIR:-target}
case ${CARGO_BUILD_TARGET:-} in
    '') ;;
    x86_64-unknown-linux-gnu) target_dir=$target_dir/$CARGO_BUILD_TARGET ;;
    *) echo 'Local batch packages only x86_64-unknown-linux-gnu.' >&2; exit 2 ;;
esac
bin=$(realpath "$target_dir/release")
tool="$bin/steamos-toolbox"
if command -v pwsh >/dev/null; then
    bash ci/ntfs-windows-recovery-smoke.sh "$tool"
    record ntfs-windows-mock PASS 'PowerShell with mocked storage only'
else
    record ntfs-windows-mock SKIPPED 'PowerShell unavailable'
fi
if [[ -x /usr/bin/mkswap || -x /usr/sbin/mkswap ]]; then
    cargo test --locked --release --lib real_swap_header_is_prepared_and_tampering_is_rejected -- --ignored
    record swap-image PASS 'Temporary regular file, no active swap'
else
    record swap-image SKIPPED 'mkswap unavailable'
fi
if [[ -n ${TOOLBOX_DECKY_FIXTURES:-} ]]; then
    export TOOLBOX_DECKY_FIXTURES
    TOOLBOX_DECKY_FIXTURES=$(realpath -- "$TOOLBOX_DECKY_FIXTURES")
    cargo test --locked --release --lib decky_system_offline_lifecycle -- --ignored
    record decky-system-files PASS 'Verified both loader versions and unit lifecycle in a temporary root, without activation'
else
    record decky-system-files SKIPPED 'No pinned loader pair supplied'
fi
if [[ -n ${TOOLBOX_ASKLINK_PACKAGE:-} ]]; then
    export TOOLBOX_ASKLINK_PACKAGE
    TOOLBOX_ASKLINK_PACKAGE=$(realpath -- "$TOOLBOX_ASKLINK_PACKAGE")
    cargo test --locked --release asklink_ -- --ignored
    record asklink-archive PASS 'Pinned vendor package; no remote session'
else
    record asklink-archive SKIPPED 'No vendor package supplied'
    echo 'SKIP AskLink vendor archive (set TOOLBOX_ASKLINK_PACKAGE)'
fi
if [[ -n ${TOOLBOX_CLOVER_ZIP:-} ]]; then
    export TOOLBOX_CLOVER_ZIP
    TOOLBOX_CLOVER_ZIP=$(realpath -- "$TOOLBOX_CLOVER_ZIP")
    bash ci/clover-upstream-smoke.sh "$tool" "$TOOLBOX_CLOVER_ZIP"
    env -u TOOLBOX_PRIMARY_VFAT_FIXTURE cargo test --locked --release --lib primary_exchange_offline_preserves_native_boot_and_refuses_drift -- --ignored
    record clover-archive PASS 'Pinned upstream archive; no live EFI write'
else
    record clover-archive SKIPPED 'No upstream ZIP supplied'
    echo 'SKIP Clover vendor archive (set TOOLBOX_CLOVER_ZIP)'
fi
bash ci/decky-state-smoke.sh "$tool"
record decky-user-state PASS 'User data fixture'
if [[ -n ${TOOLBOX_ZRAM_GENERATOR:-} ]]; then
    bash ci/zram-generator-smoke.sh "$bin/steamos-toolbox-admin" "$TOOLBOX_ZRAM_GENERATOR"
    if [[ $(sha256sum "$TOOLBOX_ZRAM_GENERATOR" | cut -d' ' -f1) == ec52309aa99a2cf7f428a1ee8d043d49ab50009a9a30c1ff52d25cd25c3dd316 ]]; then
        export TOOLBOX_ZRAM_GENERATOR
        cargo test --locked --release --lib offline_generator_install_bootstrap_and_undo -- --ignored
        record zram-component PASS 'Pinned Arch binary in temporary root'
    else
        record zram-component SKIPPED 'Different generator build'
    fi
    record zram-generator PASS 'Isolated generator fixture'
else
    record zram-component SKIPPED 'No generator supplied'
    record zram-generator SKIPPED 'No generator supplied'
    echo 'SKIP isolated zram unit generation (set TOOLBOX_ZRAM_GENERATOR)'
fi
if command -v mkfs.vfat >/dev/null && command -v fsck.vfat >/dev/null; then
    bash ci/esp-image-smoke.sh "$tool"
    record esp-image PASS 'Regular file image only'
else
    record esp-image SKIPPED 'Image tooling unavailable'
    echo 'SKIP regular ESP image tests (need dosfstools)'
fi
if command -v mkntfs >/dev/null && command -v ntfsfix >/dev/null && command -v blkid >/dev/null; then
    cargo test --locked --no-default-features --lib real_ntfs_image_dirty_bit_mirror_and_read_only_descriptor -- --ignored
    bash ci/ntfs-boot-image-smoke.sh "$tool"
    record ntfs-image PASS 'Regular file image only'
else
    record ntfs-image SKIPPED 'Image tooling unavailable'
    echo 'SKIP regular NTFS image tests (need mkntfs, ntfsfix and blkid)'
fi

export HOME="$work/home" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data"
mkdir -m 700 "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"
version=$("$tool" --version)
version=${version#SteamOS Toolbox }
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-beta\.[0-9]+$ ]]
[[ $("$bin/steamos-toolbox-admin" --version) == "SteamOS Toolbox Admin $version" ]]
pkg=steamos-toolbox-"$version"-linux-x86_64
stage="$work/$pkg"
mkdir -m 755 "$stage" "$stage/licenses"
install -m 755 "$tool" "$bin/steamos-toolbox-admin" "$stage/"
ln -s steamos-toolbox "$stage/steamdeck-toolbox"
ln -s steamos-toolbox "$stage/clover-settings"
install -m 644 ROADMAP.md FEATURES.md PARITY.md COMPATIBILITY.md TEST-PLAN.md LICENSE "$stage/"
bash ci/package-readme.sh >"$stage/README.md"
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
if [[ -n $handoff || -n ${TOOLBOX_JAMMY_ROOT:-} ]]; then
    bash ci/check-glibc.sh "$app"
    record glibc-ceiling PASS 'Both archived executables at or below GLIBC 2.35'
else
    record glibc-ceiling SKIPPED 'No handoff or Jammy runtime requested'
fi
if [[ -n ${TOOLBOX_JAMMY_ROOT:-} ]]; then
    jammy_args=("$TOOLBOX_JAMMY_ROOT" "$app")
    if [[ ${TOOLBOX_JAMMY_GUI_LIBS:-0} == 1 ]]; then jammy_args+=(--gui-libs); fi
    bash ci/jammy-cli-smoke.sh "${jammy_args[@]}"
    record jammy-cli PASS 'Extracted application and admin helper using Ubuntu 22.04 libraries'
    if [[ ${TOOLBOX_JAMMY_GUI_LIBS:-0} == 1 ]]; then
        record jammy-gui-libs PASS 'Library dependency resolution only, not a desktop session'
    else
        record jammy-gui-libs SKIPPED 'Graphical library check not requested'
    fi
else
    record jammy-cli SKIPPED 'No verified Ubuntu Base supplied'
    record jammy-gui-libs SKIPPED 'No verified Ubuntu Base supplied'
    echo 'SKIP Ubuntu 22.04 CLI runtime (set TOOLBOX_JAMMY_ROOT to verified Ubuntu Base)'
fi
"$app/steamdeck-toolbox" --version
"$app/steamos-toolbox" --inspect system --en
bash ci/release-verify-smoke.sh "$app/steamos-toolbox" "$work/$pkg.tar.gz"
record signed-offline PASS 'Exact archive; ephemeral test key'
bash ci/signed-update-https-smoke.sh "$app/steamos-toolbox" "$work/$pkg.tar.gz"
record signed-https PASS 'Loopback only; ephemeral TLS and signing keys'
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
    record x11-windows PASS 'Both packaged windows mapped on X11'
else
    record x11-windows SKIPPED 'No test display or xwininfo'
    echo 'SKIP X11 windows (use a clean X11 test display and xwininfo)'
fi
if [[ ${TOOLBOX_X11_RESOLUTIONS:-0} == 1 ]]; then
    bash ci/responsive-x11-smoke.sh "$app"
    record x11-resolutions PASS 'Both entry points, virtual 800p/1080p/1440p/2160p screens, scale and manual resize'
else
    record x11-resolutions SKIPPED 'Virtual X11 size checks not requested'
fi
if [[ ${TOOLBOX_VIRTUAL_KWIN:-0} == 1 ]]; then
    timeout 45 dbus-run-session -- bash ci/wayland-virtual-smoke.sh "$app"
    record wayland-session PASS 'Window titles and frame submission on isolated virtual KWin only'
else
    record wayland-session SKIPPED 'Virtual KWin not requested'
fi
record arm64-native NOT_TESTED 'x86_64 batch'
record steamos-hardware NOT_TESTED 'No actual device, disk, firmware or service changes'
record project-signature NOT_TESTED 'Unsigned candidate; test keys are not release keys'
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
    {
        printf 'git_tree\t%s\narchive\t%s\narchive_sha256\t%s\n' \
            "$tree" "$pkg.tar.gz" "$(sha256sum "$work/$pkg.tar.gz" | cut -d' ' -f1)"
        printf 'check\tresult\tdetail\n'
        cat "$work/checks.tsv"
    } >"$work/verification.tsv"
    (cd "$work"; sha256sum "$pkg.tar.gz" release.manifest build-info.txt verification.tsv > SHA256SUMS)
    # Do not publish test keys, the test feed, runtime logs or HOME.
    python3 ci/publish-handoff.py "$work" "$pkg.tar.gz" "$handoff"
    (cd "$handoff"; sha256sum --strict -c SHA256SUMS)
    echo "Unsigned candidate saved to $handoff"
fi
echo 'Local batch complete. Review SKIP lines. No VM or hardware acceptance implied.'
