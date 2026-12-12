#!/usr/bin/env bash
# The opt-in Rust fixture runs only in a private namespace on a fresh loop file.
set -euo pipefail
[[ $# == 5 && -v GITHUB_ACTIONS && -v GITHUB_WORKSPACE && -v RUNNER_TEMP ]]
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
out=$5
[[ "$out" == /* && ! -e "$out" && ! -L "$out" ]]
scratch=$(mktemp -d "$RUNNER_TEMP/clover-install-fixture.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
mkdir -m 700 "$scratch/home"
cp "$archive" "$scratch/CLOVERX64.efi.zip"
cp "$(realpath "$4")" "$scratch/CloverV2-5176.zip"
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
die() { echo "Clover VFAT fixture: $*" >&2; exit 1; }
[[ ! -e /esp && ! -L /esp && -f "$d/blank.img" && ! -L "$d/blank.img" ]] \
  || die 'unexpected /esp path or invalid disposable image'
[[ ! -L /efi && ( ! -e /efi || -d /efi ) ]] || die 'invalid /efi path'
mountpoint -q /efi && die 'refusing to cover an existing /efi mount'
made_efi=false
mkdir /esp
if [[ ! -d /efi ]]; then mkdir /efi; made_efi=true; fi
private_run=false
cleanup() {
  if "$private_run"; then umount /run; fi
  if mountpoint -q /efi; then umount /efi; fi
  if mountpoint -q /esp; then umount /esp; fi
  rmdir /esp
  if "$made_efi"; then rmdir /efi; fi
}
trap cleanup EXIT
trap 'printf "Clover VFAT fixture failed at line %s: %s\n" "$LINENO" "$BASH_COMMAND" >&2' ERR
mount -i -t vfat -o loop,nodev,nosuid,noexec,uid="$uid",gid="$gid",umask=077,utf8=1 -- "$d/blank.img" /esp
mkdir -p /esp/EFI/SteamOS
printf 'disposable first-install fixture\n' > /esp/EFI/SteamOS/steam.efi
# Simulate udev in this private namespace; the loop VFAT and two mounts
# are real, but the GPT ID is a fixture rather than actual firmware state.
device=$(python3 -c 'import os; n = os.stat("/esp").st_dev; print(f"{os.major(n)}:{os.minor(n)}")')
[[ "$device" =~ ^[0-9]+:[0-9]+$ ]] || die 'unable to determine fixture image device number'
# Some runner images have no udev state. Overlay /run in this mount
# namespace rather than creating a directory in the runner's live /run.
[[ -d /run && ! -L /run ]] || die 'runner has no real /run directory'
mount -t tmpfs -o mode=0755,nosuid,nodev,noexec,size=4m tmpfs /run
private_run=true
mkdir -m 755 /run/udev /run/udev/data
cat > "/run/udev/data/b$device" <<'UDEV'
E:ID_PART_ENTRY_SCHEME=gpt
E:ID_PART_ENTRY_TYPE=c12a7328-f81f-11d2-ba4b-00a0c93ec93b
E:ID_PART_ENTRY_UUID=7ae05710-01b7-41e5-acab-e0bdd04174a7
E:ID_FS_TYPE=vfat
E:ID_FS_UUID=5555-AA01
UDEV
chmod 644 "/run/udev/data/b$device"
run_fixture() {
  runuser -u "$user" -- env "GITHUB_ACTIONS=true" "RUNNER_TEMP=$runner" \
    "TOOLBOX_TEST_CLOVER_HOME=$d/home" "TOOLBOX_TEST_CLOVER_ZIP=$d/CLOVERX64.efi.zip" "TOOLBOX_TEST_CLOVER_5175=$d/older.efi" \
    "TOOLBOX_TEST_CLOVER_FULL_ZIP=$d/CloverV2-5176.zip" "TOOLBOX_TEST_CLOVER_PHASE=$1" "$binary" clover::install::tests::real_vfat_first_install_and_exact_rollback --exact --ignored --nocapture
}
echo "Clover VFAT fixture: calibrated image and isolated udev state for device $device"
runuser -u "$user" -- env "TOOLBOX_PRIMARY_VFAT_FIXTURE=/esp" "TOOLBOX_CLOVER_ZIP=$d/CloverV2-5176.zip" \
  "$binary" clover::install::replace::primary_tests::primary_exchange_offline_preserves_native_boot_and_refuses_drift --exact --ignored --nocapture
run_fixture update
mount --bind /esp /efi
sed -i 's/5555-AA01/5555-BB01/' "/run/udev/data/b$device"
run_fixture wrong-fat
sed -i 's/5555-BB01/5555-AA01/' "/run/udev/data/b$device"
run_fixture new-mount
cmp /efi/EFI/CLOVER/CLOVERX64.efi "$d/older.efi"
test ! -e /esp/EFI/BOOT
FIXTURE
# Output only the disposable image captured before rollback, and only if all
# rollback and readback assertions passed.
test -f "$scratch/official-applied.img" && test ! -L "$scratch/official-applied.img"
cp --no-clobber -- "$scratch/official-applied.img" "$out"
