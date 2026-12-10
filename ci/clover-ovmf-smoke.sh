#!/usr/bin/env bash
# Boot only a newly created FAT image with a private firmware-variable copy.
set -euo pipefail
[[ $# == 2 && $(id -u) != 0 ]]
tool=$(realpath "$1")
archive=$(realpath "$2")
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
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
code=/usr/share/OVMF/OVMF_CODE_4M.fd
vars=/usr/share/OVMF/OVMF_VARS_4M.fd
test -r "$code" && test -r "$vars"
cp "$vars" "$scratch/vars.fd"
python3 ci/clover-ovmf-witness.py "$scratch" "$code"
