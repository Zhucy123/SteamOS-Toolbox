#!/usr/bin/env bash
# CI-only: build a new disk image and use a private mount namespace.
set -euo pipefail
if [[ $# != 2 || -z ${RUNNER_TEMP:-} || ${GITHUB_ACTIONS:-} != true ]]; then
  echo "This fixture is only for the disposable GitHub Actions runner." >&2
  exit 2
fi
binary=$(readlink -f "$1")
case "$binary" in "$GITHUB_WORKSPACE"/target/release/steamos-toolbox) ;; *) exit 2;; esac
uid=$(id -u)
gid=$(id -g)
username=$(id -un)
scratch=$(mktemp -d "$RUNNER_TEMP/clover-vfat.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
mkdir -m 700 "$scratch/home"
truncate -s 64M "$scratch/fixture.img"
truncate -s 64M "$scratch/restored.img"
mkfs.vfat -F 32 "$scratch/restored.img" >/dev/null
mkfs.vfat -F 32 "$scratch/fixture.img" >/dev/null
[[ $2 = verify ]]
sudo unshare --mount --propagation private bash -s -- "$scratch" "$binary" "$uid" "$gid" "$username" <<'FIXTURE'
set -euo pipefail
scratch=$1
binary=$2
uid=$3
gid=$4
username=$5
[[ "$uid" != 0 ]] && [[ ! -e /esp && ! -L /esp && ! -e /efi && ! -L /efi ]]
[[ -f "$scratch/fixture.img" && ! -L "$scratch/fixture.img" ]]
mkdir /esp
cleanup() {
  if mountpoint -q /esp; then umount /esp; fi
  if mountpoint -q /efi; then umount /efi; fi
  if [[ -d /efi ]]; then rmdir /efi; fi
  rmdir /esp
}
trap cleanup EXIT
mount -i -t vfat -o loop,nodev,nosuid,noexec,uid="$uid",gid="$gid",umask=077,utf8=1 -- "$scratch/fixture.img" /esp
mkdir -p /esp/EFI/CLOVER/drivers/UEFI /esp/EFI/CLOVER/themes/Empty
mkdir -p /esp/EFI/Microsoft/Boot /esp/EFI/SteamOS /esp/EFI/BOOT /esp/top-empty
printf 'fixture-other-vendor\n' > /esp/EFI/Microsoft/Boot/bootmgfw.efi
printf 'fixture-steamos\n' > /esp/EFI/SteamOS/steam.efi
printf 'fixture-fallback\n' > /esp/EFI/BOOT/BOOTX64.EFI
printf 'root file\n' > /esp/readme.txt
printf 'fixture-loader\n' > /esp/EFI/CLOVER/CLOVERX64.efi
printf 'fixture-driver\n' > /esp/EFI/CLOVER/drivers/UEFI/Fixture.efi
printf '<plist version="1.0"><dict><key>Boot</key><dict><key>Timeout</key><integer>5</integer></dict></dict></plist>\n' > /esp/EFI/CLOVER/config.plist
cp /esp/EFI/CLOVER/config.plist "$scratch/original.plist"
tool() {
  runuser -u "$username" -- env HOME="$scratch/home" "$binary" "$@"
}
drafts="$scratch/home/.steamos-toolbox-drafts"
tool --inspect clover --en | grep -F '/esp: Configuration found · directory writable'
tool --action clover-backup /esp --apply
backup=$(find "$drafts" -maxdepth 1 -type d -name 'clover-*' -printf '%f\n')
[[ "$backup" =~ ^clover-[A-Za-z0-9]{5,24}$ ]]
tool --action clover-rehearse "$backup" --apply
rehearsal=$(find "$drafts" -maxdepth 1 -type d -name 'clover-rehearsal-*' -printf '%f\n')
diff -r /esp/EFI/CLOVER "$drafts/$rehearsal/CLOVER"
tool --action clover-settings-draft '/esp|9|-|-' --apply
draft=$(find "$drafts" -maxdepth 1 -type d -name 'clover-settings-*' -printf '%f\n')
[[ "$draft" =~ ^clover-settings-[A-Za-z0-9]{5,24}$ ]]
tool --action clover-settings-apply "/esp|$draft" --apply
cmp "$drafts/$draft/config.plist" /esp/EFI/CLOVER/config.plist
printf 'external edit\n' >> /esp/EFI/CLOVER/config.plist
if tool --action clover-settings-rollback "/esp|$draft" --apply; then
  echo 'Should reject a newer, unrelated edit.' >&2
  exit 1
fi
grep -q 'external edit' /esp/EFI/CLOVER/config.plist
cp "$drafts/$draft/config.plist" /esp/EFI/CLOVER/config.plist
tool --action clover-settings-rollback "/esp|$draft" --apply
cmp "$scratch/original.plist" /esp/EFI/CLOVER/config.plist
diff -r /esp/EFI/CLOVER "$drafts/$rehearsal/CLOVER"
mount -i -o remount,ro,nodev,nosuid,noexec /esp
tool --inspect clover --en | grep -F '/esp: Configuration found · read only'
if tool --action clover-settings-apply "/esp|$draft" --apply; then
  echo 'Should refuse replacement on a read-only EFI mount.' >&2
  exit 1
fi
cmp "$scratch/original.plist" /esp/EFI/CLOVER/config.plist
tool --action clover-esp-backup /esp --apply
esp_id=$(find "$drafts" -maxdepth 1 -type d -name 'esp-files-*' -printf '%f\n')
[[ "$esp_id" =~ ^esp-files-[A-Za-z0-9]{5,24}$ ]]
tool --action clover-esp-rehearse "$esp_id" --apply
esp_rehearsal=$(find "$drafts" -maxdepth 1 -type d -name 'esp-rehearsal-*' -print)
diff -r /esp "$esp_rehearsal/ESP"
mkdir /efi
mount --bind /esp/EFI /efi
error=$(tool --action clover-esp-backup /efi --apply 2>&1) && exit 1
grep -F 'Expected the exact root' <<< "$error"
umount /efi
[[ -f "$scratch/restored.img" && ! -L "$scratch/restored.img" ]]
mount -i -t vfat -o loop,nodev,nosuid,noexec,uid="$uid",gid="$gid",umask=077,utf8=1 -- "$scratch/restored.img" /efi
# Only CI copies files onto a disposable target. The application just verifies it.
cp -R --no-preserve=mode,ownership "$esp_rehearsal/ESP/." /efi
printf 'foreign file\n' > /efi/foreign.txt
error=$(tool --action clover-esp-verify "/efi|$esp_id" --apply 2>&1) && exit 1
grep -F 'ESP file tree or SHA-512 manifest mismatch' <<< "$error"
rm /efi/foreign.txt
mount -i -o remount,ro,nodev,nosuid,noexec /efi
tool --action clover-esp-verify "/efi|$esp_id" --apply
test -d /efi/top-empty && test -f /efi/EFI/Microsoft/Boot/bootmgfw.efi
diff -r /esp /efi
printf '%s\n' 'VFAT image: complete backup, rehearsal, single-file apply, changed-content rejection, exact rollback passed.'
FIXTURE
