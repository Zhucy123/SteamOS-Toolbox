#!/usr/bin/env bash
# The opt-in Rust fixture runs only in a private namespace on a fresh loop file.
set -euo pipefail
[[ $# == 3 && -v GITHUB_ACTIONS && -v GITHUB_WORKSPACE && -v RUNNER_TEMP ]]
[[ "$GITHUB_ACTIONS" == true && -n "$RUNNER_TEMP" && $(id -u) != 0 ]]
binary=$(realpath "$1")
# Cargo's artifact JSON supplies the executable; rustc may place it in
# either layout. Keep privileged runuser restricted to that one test binary.
workspace=$(realpath "$GITHUB_WORKSPACE")
relative=${binary#"$workspace"/}
layout='^target/debug/(deps|build/steamdeck-toolbox/[a-f0-9]+/out)/steamdeck_toolbox-[a-f0-9]+$'
if [[ ! "$relative" =~ $layout || ! -f "$binary" || ! -x "$binary" ]]; then
  printf 'Refusing an unexpected Cargo test artifact path.\n' >&2
  exit 1
fi
archive=$(realpath "$2")
older=$(realpath "$3")
scratch=$(mktemp -d "$RUNNER_TEMP/clover-install-fixture.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
mkdir -m 700 "$scratch/home"
cp "$archive" "$scratch/CLOVERX64.efi.zip"
printf '%s  %s\n' f1b2af31fe66677b4f541fdaa76e926d7fb071c541e4e2991738638eba4bbd1b "$older" | sha256sum -c -
[[ $(unzip -Z1 "$older") == CLOVERX64.efi ]]
unzip -p "$older" CLOVERX64.efi > "$scratch/older.efi"
truncate -s 64M "$scratch/blank.img"
mkfs.vfat -F 32 "$scratch/blank.img" >/dev/null
sudo unshare --mount --propagation private bash -s -- "$scratch" "$binary" "$(id -un)" "$(id -u)" "$(id -g)" "$RUNNER_TEMP" <<'FIXTURE'
set -euo pipefail
d=$1
binary=$2
user=$3
uid=$4
gid=$5
runner=$6
[[ ! -e /esp && ! -L /esp && -f "$d/blank.img" && ! -L "$d/blank.img" ]]
mkdir /esp
cleanup() {
  if mountpoint -q /esp; then umount /esp; fi
  rmdir /esp
}
trap cleanup EXIT
mount -i -t vfat -o loop,nodev,nosuid,noexec,uid="$uid",gid="$gid",umask=077,utf8=1 -- "$d/blank.img" /esp
mkdir -p /esp/EFI/SteamOS
printf 'disposable first-install fixture\n' > /esp/EFI/SteamOS/steam.efi
runuser -u "$user" -- env "GITHUB_ACTIONS=true" "RUNNER_TEMP=$runner" \
  "TOOLBOX_TEST_CLOVER_HOME=$d/home" "TOOLBOX_TEST_CLOVER_ZIP=$d/CLOVERX64.efi.zip" "TOOLBOX_TEST_CLOVER_5175=$d/older.efi" \
  "$binary" clover::install::tests::real_vfat_first_install_and_exact_rollback --exact --ignored --nocapture
test ! -e /esp/EFI/CLOVER && test ! -e /esp/EFI/BOOT
test "$(find /esp -type f | wc -l)" = 1
FIXTURE
