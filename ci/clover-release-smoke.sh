#!/usr/bin/env bash
# The official EFI executable is verified, never run or written to an ESP.
set -euo pipefail
[[ $# == 2 && $(id -u) != 0 ]]
tool=$(realpath "$1")
zip=$(realpath "$2")
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch/home"
mkdir -m 700 "$HOME"
mkdir "$scratch/modified"
"$tool" --action clover-release-stage "$zip"
test ! -e "$HOME/.steamos-toolbox-drafts"
"$tool" --action clover-release-stage "$zip" --apply
root="$HOME/.steamos-toolbox-drafts"
folder=$(find "$root" -maxdepth 1 -type d -name 'clover-release-*' -printf '%f\n')
[[ "$folder" =~ ^clover-release-[A-Za-z0-9]{5,24}$ ]]
"$tool" --action clover-release-verify "$folder" --apply
test "$(stat -c %a "$root/$folder")" = 700
test "$(stat -c %a "$root/$folder/CLOVERX64.efi")" = 600
printf '%s  %s\n' 62320b98e72ab7c22f75b2896cfe384894e7200fdefc6d901c154c5bd56e135d \
  "$root/$folder/CLOVERX64.efi" | sha256sum -c
cp "$zip" "$scratch/modified/CLOVERX64.efi.zip"
printf '\000' | dd of="$scratch/modified/CLOVERX64.efi.zip" bs=1 seek=0 conv=notrunc status=none
if "$tool" --action clover-release-stage "$scratch/modified/CLOVERX64.efi.zip" --apply; then
  echo 'Modified archive should not stage' >&2
  exit 1
fi
test "$(find "$root" -maxdepth 1 -type d -name 'clover-release-*' -printf '%f\n')" = "$folder"
"$tool" --action clover-release-rehearse "$folder" --apply
vm=$(find "$root" -maxdepth 1 -type d -name 'clover-vm-*' -print)
cmp "$root/$folder/CLOVERX64.efi" "$vm/EFI/BOOT/BOOTX64.EFI"
cmp "$vm/EFI/BOOT/BOOTX64.EFI" "$vm/EFI/CLOVER/CLOVERX64.efi"
grep -F '<integer>-1</integer>' "$vm/EFI/CLOVER/config.plist"
test "$(find "$vm" -type f | wc -l)" = 4
touch "$root/$folder/extra.efi"
if "$tool" --action clover-release-verify "$folder" --apply; then
  echo 'Unexpected file should prevent verification' >&2
  exit 1
fi
if "$tool" --action clover-release-rehearse "$folder" --apply; then
  echo 'Foreign stage contents should prevent rehearsal' >&2
  exit 1
fi
test "$(find "$root" -maxdepth 1 -type d -name 'clover-vm-*' -print)" = "$vm"
rm "$root/$folder/extra.efi"
printf '\000' | dd of="$root/$folder/CLOVERX64.efi" bs=1 seek=0 conv=notrunc status=none
if "$tool" --action clover-release-verify "$folder" --apply; then
  echo 'Modified loader should not verify' >&2
  exit 1
fi
echo 'Official Clover stage, re-verification, and rejection of foreign and changed files passed.'
