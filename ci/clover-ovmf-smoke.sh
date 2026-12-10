#!/usr/bin/env bash
# Boot only a newly created FAT image with a private firmware-variable copy.
set -euo pipefail
[[ ( $# == 2 || $# == 3 ) && $(id -u) != 0 ]]
tool=$(realpath "$1")
archive=$(realpath "$2")
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
if [[ $# == 3 ]]; then
  # Capture is the actual VFAT test disk immediately after replacing Clover.
  # Keep it untouched and add a USB fallback only to the guest boot copy.
  [[ ! -L "$3" && -f "$3" ]]
  applied=$(realpath "$3")
  [[ "$(stat -c %s "$applied")" == 67108864 ]]
  before=$(sha256sum "$applied")
  mdir -i "$applied" ::/EFI/CLOVER/drivers/UEFI/FSInject.efi
  if mdir -i "$applied" ::/EFI/BOOT >/dev/null 2>&1; then
    echo 'Unexpected EFI fallback in the captured installed image' >&2
    exit 1
  fi
  expected=$(unzip -p "$archive" CLOVERX64.efi | sha256sum)
  mcopy -i "$applied" ::/EFI/CLOVER/CLOVERX64.efi "$scratch/vendor.efi"
  printf '%s  %s\n' "${expected%% *}" "$scratch/vendor.efi" | sha256sum -c -
  mcopy -i "$applied" ::/EFI/CLOVER/config.plist "$scratch/config.plist"
  grep -F '<integer>-1</integer>' "$scratch/config.plist"
  cp -- "$applied" "$scratch/boot.img"
  mmd -i "$scratch/boot.img" ::/EFI/BOOT
  mcopy -i "$scratch/boot.img" "$scratch/vendor.efi" ::/EFI/BOOT/BOOTX64.EFI
else
  export HOME="$scratch/home"
  mkdir -m 700 "$HOME"
  "$tool" --action clover-release-stage "$archive" --apply
  root="$HOME/.steamos-toolbox-drafts"
  release=$(find "$root" -maxdepth 1 -type d -name 'clover-release-*' -printf '%f\n')
  [[ "$release" =~ ^clover-release-[A-Za-z0-9]{5,24}$ ]]
  "$tool" --action clover-release-rehearse "$release" --apply
  vm=$(find "$root" -maxdepth 1 -type d -name 'clover-vm-*' -print)
  test -f "$vm/EFI/BOOT/BOOTX64.EFI"
  truncate -s 64M "$scratch/boot.img"
  mkfs.vfat -F 32 -n CLOVERTEST "$scratch/boot.img" >/dev/null
  # The only medium supplied to this VM is this regular, newly created image.
  mcopy -s -i "$scratch/boot.img" "$vm/EFI" ::
fi
code=/usr/share/OVMF/OVMF_CODE_4M.fd
vars=/usr/share/OVMF/OVMF_VARS_4M.fd
test -r "$code" && test -r "$vars"
cp "$vars" "$scratch/vars.fd"
python3 ci/clover-ovmf-witness.py "$scratch" "$code"
if [[ $# == 3 ]]; then
  printf '%s\n' "$before" | sha256sum --check -
  echo 'The applied official Clover VFAT image copy rendered its menu in isolated OVMF; the captured image remained byte-identical.'
fi
