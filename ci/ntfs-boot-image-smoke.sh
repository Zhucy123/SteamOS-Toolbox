#!/usr/bin/env bash
# Only the temporary regular images constructed here are touched; no mounts.
set -euo pipefail
[[ $# == 1 && $(id -u) != 0 ]]
tool=$(realpath "$1")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export HOME="$work/home"
mkdir -m700 "$HOME"
reference="$work/reference.img"
source="$work/damaged.img"
truncate -s 32M "$reference"
mkntfs -F -Q -s 512 -c 4096 "$reference" >/dev/null 2>&1
uuid=$(blkid -p -s UUID -o value -- "$reference")
[[ "$uuid" =~ ^[0-9A-Fa-f]{16}$ ]]
cp "$reference" "$source"
printf '\000\000' | dd iflag=fullblock of="$source" bs=1 seek=510 conv=notrunc status=none
before=$(sha512sum -- "$source")
"$tool" --action ntfs-image-boot-rehearse "$uuid|$source" | grep -F 'Does not verify hibernation'
[[ ! -e "$HOME/.steamos-toolbox-drafts" ]]
for bad in "0000000000000000|$source" "$uuid|$reference"; do
  if "$tool" --action ntfs-image-boot-rehearse "$bad" --apply; then exit 1; fi
done
ln -s "$source" "$work/linked.img"
if "$tool" --action ntfs-image-boot-rehearse "$uuid|$work/linked.img" --apply; then exit 1; fi
cp "$source" "$work/changed.img"
printf 'Q' | dd iflag=fullblock of="$work/changed.img" bs=1 seek=4 conv=notrunc status=none
if "$tool" --action ntfs-image-boot-rehearse "$uuid|$work/changed.img" --apply; then exit 1; fi
[[ ! -e "$HOME/.steamos-toolbox-drafts" ]]
"$tool" --action ntfs-image-boot-rehearse "$uuid|$source" --apply
outputs=("$HOME"/.steamos-toolbox-drafts/ntfs-boot-rehearsal-*/image-copy.img)
[[ ${#outputs[@]} == 1 && -f ${outputs[0]} ]]
cmp -- "$reference" "${outputs[0]}"
[[ $(sha512sum -- "$source") == "$before" ]]
[[ $(stat -c %a "${outputs[0]}") == 600 && $(stat -c %a "$(dirname "${outputs[0]}")") == 700 ]]
ntfsfix -n "${outputs[0]}" >/dev/null
echo 'Real NTFS image: reconstructed only the missing two-byte trailer in a private copy; original SHA-512 unchanged.'
