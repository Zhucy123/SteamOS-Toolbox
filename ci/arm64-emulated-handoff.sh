#!/usr/bin/env bash
# Build/test an ARM64 user-mode preview on Linux x86_64. No sudo, binfmt, VM or CI dispatch.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# != 3 || $(id -u) == 0 || $(uname -sm) != 'Linux x86_64' || $3 != /* ]]; then
    echo 'Usage: bash ci/arm64-emulated-handoff.sh /absolute/qemu-aarch64 /verified/Ubuntu-arm64-root /new/output' >&2
    exit 2
fi
qemu=$(realpath -e -- "$1")
root=$(realpath -e -- "$2")
out=$3
parent=$(realpath -e -- "$(dirname -- "$out")")
[[ $out == "$parent/$(basename -- "$out")" && -x $qemu && $root != / && ! -e $out && ! -L $out ]]
loader=$(realpath -e -- "$root/lib/ld-linux-aarch64.so.1")
[[ $loader == "$root/"* ]]
readelf -h "$loader" | grep -q AArch64
ident=$("$qemu" -L "$root" "$loader" --version)
[[ $ident == *'Ubuntu GLIBC 2.35'* ]]
source_tree() {
    git diff --quiet -- && [[ -z $(git ls-files --others --exclude-standard) ]] || {
        echo 'Please commit or stage all source changes first.' >&2
        return 1
    }
    git write-tree
}
tree=$(source_tree)
cc=$(command -v "${TOOLBOX_ARM64_CC:-aarch64-linux-gnu-gcc}")
[[ $("$cc" -dumpmachine) == aarch64-linux-gnu ]]
# Keep the Cortex-A53 erratum fix requested by the standard Rust target.
# On this path the distro's ARM64 GNU linker implements it.
export CARGO_BUILD_TARGET=aarch64-unknown-linux-gnu
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$cc"
export CC_aarch64_unknown_linux_gnu="$cc"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS='-C link-arg=-fuse-ld=bfd'
cargo build --locked --release --bin steamos-toolbox
binary=$(realpath -e -- "${CARGO_TARGET_DIR:-target}/$CARGO_BUILD_TARGET/release/steamos-toolbox")
elf=$(LC_ALL=C readelf -W -h "$binary")
[[ $elf == *AArch64* && $elf == *ELF64* ]]
dynamic=$(LC_ALL=C readelf -W -d "$binary")
[[ $dynamic != *'(RPATH)'* && $dynamic != *'(RUNPATH)'* ]]
versions=$(LC_ALL=C readelf -W -V "$binary")
[[ $versions != *GLIBC_PRIVATE* ]]
highest=$(grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' <<<"$versions" | sort -Vu | tail -n1)
[[ -n $highest && $(printf '%s\n' 2.35 "${highest#GLIBC_}" | sort -V | tail -n1) == 2.35 ]]
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -m 700 "$work/home" "$work/config" "$work/data" "$work/cache"
run=(env -i "HOME=$work/home" "XDG_CONFIG_HOME=$work/config" "XDG_DATA_HOME=$work/data"
     "XDG_CACHE_HOME=$work/cache" PATH=/nonexistent LANG=C.UTF-8 "$qemu" -L "$root")
version=$("${run[@]}" "$binary" --version)
version=${version#SteamOS Toolbox }
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+-beta\.[0-9]+$ ]]
pkg=steamos-toolbox-"$version"-linux-aarch64-preview
stage="$work/$pkg"
mkdir -m 755 "$stage" "$stage/licenses"
install -m 755 "$binary" "$stage/steamos-toolbox"
install -m 644 LICENSE COMPATIBILITY.md FEATURES.md PARITY.md TEST-PLAN.md "$stage/"
bash ci/package-readme.sh >"$stage/README.md"
install -m 644 licenses/LicenseRef-Slint-Royalty-free-2.0.md licenses/OFL-Toolbox-UI-SC.txt "$stage/licenses/"
LC_ALL=C tar --format=ustar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 \
    -C "$work" -cf - "$pkg" | gzip -n > "$work/$pkg.tar.gz"
mkdir "$work/unpack"
tar -xzf "$work/$pkg.tar.gz" -C "$work/unpack"
app="$work/unpack/$pkg/steamos-toolbox"
cmp "$app" "$binary"
test ! -e "$work/unpack/$pkg/steamos-toolbox-admin"
"${run[@]}" "$app" --inspect system --en | grep -Fx 'Build architecture: aarch64'
"${run[@]}" "$app" --inspect flatpak --en >/dev/null
"${run[@]}" "$app" --action install org.mozilla.firefox | grep -F 'No changes made.'
for op in 'ge-install latest' decky-service-install krdc-install 'clover-esp-backup /esp'; do
    read -r -a args <<<"$op"
    if "${run[@]}" "$app" --action "${args[@]}" >"$work/refused" 2>&1; then exit 1; fi
    grep -F 'not available on this build architecture' "$work/refused"
done
for flag in --install-release-feed --check-startup-https; do
    args=("$flag")
    if [[ $flag == --install-release-feed ]]; then
        args+=(/unused --public-key invalid --to "$work/unused" --apply)
    fi
    if "${run[@]}" "$app" "${args[@]}" >"$work/refused" 2>&1; then exit 1; fi
    grep -F 'not available on this build architecture' "$work/refused"
done
test ! -e "$work/unused"
[[ $(source_tree) == "$tree" ]]
{
    printf 'PRIVATE UNSIGNED ARM64 PREVIEW, QEMU USER MODE ONLY\ngit_tree=%s\n' "$tree"
    printf 'archive_sha256=%s\n' "$(sha256sum "$work/$pkg.tar.gz" | cut -d' ' -f1)"
    printf 'PASS: AArch64 ELF (%s); CLI and Flatpak preview on emulated Ubuntu 22.04\n' "$highest"
    printf 'PASS: x86-only actions refused; no admin helper in the archive\n'
    printf 'NOT TESTED: native ARM64, graphical window, SteamOS hardware, vendor apps, update channel\n'
} >"$work/verification.txt"
(cd "$work"; sha256sum "$pkg.tar.gz" verification.txt > SHA256SUMS)
# mkdir reserves a fresh directory; never overwrite an earlier candidate.
umask 077
mkdir -- "$out"
install -m 600 "$work/$pkg.tar.gz" "$work/verification.txt" "$work/SHA256SUMS" "$out/"
(cd "$out"; sha256sum --strict -c SHA256SUMS)
echo 'ARM64 preview passed emulated command-line checks; not a native or real-device result.'
