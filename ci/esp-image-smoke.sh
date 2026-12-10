#!/usr/bin/env bash
# No devices or mounts: exercise the actual CLI on a fresh private regular image.
set -euo pipefail
[[ $# == 1 && $(id -u) != 0 ]]
tool=$(realpath "$1")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -m 700 "$work/home"
export HOME="$work/home"
image="$work/input.img"
mkfs.vfat -C -F 32 -i 13572468 "$image" 65536 >/dev/null
sha256sum "$image" > "$work/source.sha"
"$tool" --action esp-image-import "$image"
[[ ! -e "$HOME/.steamos-toolbox-drafts" ]]
"$tool" --action esp-image-import "$image" --apply
backup=$(find "$HOME/.steamos-toolbox-drafts" -maxdepth 1 -type d -name 'esp-image-*' -printf '%f\n')
[[ "$backup" =~ ^esp-image-[A-Za-z0-9]{5,24}$ ]]
"$tool" --action esp-image-verify "$backup" --apply
"$tool" --action esp-image-rehearse "$backup" --apply
rehearsal=$(find "$HOME/.steamos-toolbox-drafts" -maxdepth 1 -type d -name 'esp-image-rehearsal-*')
cmp "$image" "$rehearsal/ESP.img"
fsck.vfat -n "$rehearsal/ESP.img"
sha256sum --check "$work/source.sha"
ln -s -- "$image" "$work/linked.img"
for invalid in "$work/linked.img" /dev/null; do
  if "$tool" --action esp-image-import "$invalid" --apply; then
    echo 'Expected an input file identity refusal.' >&2; exit 1
  fi
done
cp -- "$image" "$work/invalid.img"
printf '\001' | dd of="$work/invalid.img" bs=1 seek=3139 count=1 conv=notrunc status=none
if "$tool" --action esp-image-import "$work/invalid.img" --apply; then
  echo 'Primary/backup boot metadata disagreement passed unexpectedly.' >&2; exit 1
fi
stored="$HOME/.steamos-toolbox-drafts/$backup/ESP.img"
printf '\177' | dd of="$stored" bs=1 seek=67108863 count=1 conv=notrunc status=none
if "$tool" --action esp-image-rehearse "$backup" --apply; then
  echo 'Expected an altered byte refusal.' >&2; exit 1
fi
[[ "$(find "$HOME/.steamos-toolbox-drafts" -maxdepth 1 -type d -name 'esp-image-rehearsal-*' | wc -l)" = 1 ]]
echo 'ESP raw regular image verified and rehearsed byte-for-byte; malformed or changed inputs refused.'
