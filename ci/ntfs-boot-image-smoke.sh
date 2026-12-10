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

# Corrupt only the final byte pair of the redundant sector in another image.
alt="$work/backup-trailer.img"
cp "$reference" "$alt"
size=$(stat -c %s "$alt")
printf '\000\000' | dd iflag=fullblock of="$alt" bs=1 seek="$((size - 2))" conv=notrunc status=none
before_alt=$(sha512sum -- "$alt")
act=ntfs-image-backup-boot-rehearse
"$tool" --action "$act" "$uuid|$alt" | grep -F 'missing backup NTFS boot-sector trailer'
cp "$alt" "$work/both.img"
printf '\000\000' | dd iflag=fullblock of="$work/both.img" bs=1 seek=510 conv=notrunc status=none
cp "$alt" "$work/nonzero.img"
printf '\377' | dd iflag=fullblock of="$work/nonzero.img" bs=1 seek="$((size - 2))" conv=notrunc status=none
cp "$alt" "$work/different-body.img"
printf 'Q' | dd iflag=fullblock of="$work/different-body.img" bs=1 seek="$((size - 512 + 4))" conv=notrunc status=none
cp "$alt" "$work/wrong-boundary.img"
truncate -s "$((size + 512))" "$work/wrong-boundary.img"
for bad in "$reference" "$source" "$work"/{both,nonzero,different-body,wrong-boundary}.img; do
  if "$tool" --action "$act" "$uuid|$bad" --apply; then exit 1; fi
done
if "$tool" --action ntfs-image-boot-rehearse "$uuid|$alt" --apply; then exit 1; fi
existing=("$HOME"/.steamos-toolbox-drafts/ntfs-boot-rehearsal-*)
[[ ${#existing[@]} == 1 ]]
"$tool" --action "$act" "$uuid|$alt" --apply
actual=("$HOME"/.steamos-toolbox-drafts/ntfs-boot-rehearsal-*)
[[ ${#actual[@]} == 2 ]]
for folder in "${actual[@]}"; do
  if [[ "$folder" == "${existing[0]}" ]]; then continue; fi
  cmp -- "$reference" "$folder/image-copy.img"
  ntfsfix -n "$folder/image-copy.img" >/dev/null
  python3 - "$folder/rehearsal-v1.json" "$alt" "$folder/image-copy.img" <<'PY'
import hashlib
import json
import pathlib
import sys
receipt, original_image, output_image = map(pathlib.Path, sys.argv[1:])
r = json.loads(receipt.read_text())
size = original_image.stat().st_size
assert r["boot_sector"] == "backup"
assert r["changed_offsets"] == [size - 2, size - 1]
assert r["hibernation_checked"] is False
for name, path in [("source_sha512", original_image), ("output_sha512", output_image)]:
    with path.open("rb") as f:
        assert r[name] == hashlib.sha512(f.read()).hexdigest()
PY
done
[[ $(sha512sum -- "$alt") == "$before_alt" ]]
echo 'Real NTFS image: recovered exactly the final two bytes of the backup boot sector; original SHA-512 unchanged.'
