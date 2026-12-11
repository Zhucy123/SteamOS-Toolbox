#!/usr/bin/env bash
# CI-only: create a disposable filesystem. Never invoke swapon or swapoff.
set -euo pipefail
[[ $# == 1 && ${GITHUB_ACTIONS:-} == true && -n ${RUNNER_TEMP:-} && $(id -u) != 0 ]]
tool=$(realpath "$1")
runner=$(realpath "$RUNNER_TEMP")
relative=${tool#"$runner"/}
[[ "$relative" =~ ^toolbox-btrfs-bin\.[[:alnum:]]+/steamos-toolbox-[[:alnum:]_.-]+-linux-x86_64/steamos-toolbox-admin$ && -f "$tool" && -x "$tool" ]]
fixture=$(mktemp -d "$RUNNER_TEMP/toolbox-btrfs.XXXXXXXX")
trap 'rm -rf -- "$fixture"' EXIT
truncate -s 4G "$fixture/blank.btrfs"
mkfs.btrfs -q -f "$fixture/blank.btrfs"
truncate -s 4G "$fixture/shared.btrfs"
mkfs.btrfs -q -f "$fixture/shared.btrfs"
sudo unshare --mount --propagation private bash -s -- "$fixture" "$tool" <<'FIXTURE'
set -euo pipefail
fixture=$1
tool=$2
target=/var/lib/steamos_toolbox
top=/var/lib/steamos_toolbox_btrfs_top
[[ -f "$fixture/blank.btrfs" && ! -L "$fixture/blank.btrfs" && -d /run/systemd/system ]]
cleanup() {
  umount /etc/fstab 2>/dev/null || true
  umount /etc/systemd/system 2>/dev/null || true
  umount "$target" 2>/dev/null || true
  umount "$top" 2>/dev/null || true
  umount /var/lib 2>/dev/null || true
}
trap cleanup EXIT
mount -t tmpfs -o mode=0755,uid=0,gid=0,nodev,nosuid,noexec tmpfs /var/lib
mkdir -m 700 "$target"
mount -t btrfs -o loop,subvolid=5,nodev,nosuid,noexec "$fixture/blank.btrfs" "$target"
chmod 700 "$target"
mount -t tmpfs -o mode=0755,uid=0,gid=0,nodev,nosuid,noexec tmpfs /etc/systemd/system
install -o root -g root -m 0644 /dev/null /etc/systemd/system/.fixture-fstab
mount --bind /etc/systemd/system/.fixture-fstab /etc/fstab
swap_state() { awk 'NR > 1 { print $1, $2, $3, $5 }' /proc/swaps | LC_ALL=C sort; }
swap_state > "$fixture/live-swaps-before"
swap="$target/ready/swapfile"
unit=$(systemd-escape --path --suffix=swap "$swap")
wants="/etc/systemd/system/swap.target.wants/$unit"
printf 'foreign data\n' > "$target/foreign.txt"
err=$("$tool" swap prepare-btrfs 1g --apply 2>&1) && exit 1
grep -F 'contains unexpected data' <<< "$err"
[[ ! -e "$swap" && $(cat "$target/foreign.txt") == 'foreign data' ]]
rm "$target/foreign.txt"
error=$("$tool" swap prepare-btrfs 16g --apply 2>&1) && exit 1
grep -F 'Not enough free space' <<< "$error"
"$tool" swap prepare-btrfs 1g --apply
[[ $(stat -c '%a:%s' "$swap") == '600:1073741824' ]]
[[ $(blkid -p -s TYPE -o value "$swap") == swap ]]
[[ $(btrfs inspect-internal map-swapfile -r "$swap") =~ ^[0-9]+$ ]]
[[ ! -e "$wants" ]]
"$tool" swap arm --apply
grep -Fx "ConditionPathIsMountPoint=$target" "/etc/systemd/system/$unit"
[[ $(readlink "$wants") == "../$unit" ]]
"$tool" swap rollback --apply
[[ ! -L "$wants" && -f "$swap" ]]
"$tool" swap arm --apply
"$tool" swap rollback --apply
swap_state | cmp "$fixture/live-swaps-before" -
printf 'dedicated Btrfs: real NOCOW swap file, mapping verification, arm, rollback and rearm passed; live swap unchanged.\n'
umount "$target"
mkdir -m 700 "$top"
mount -t btrfs -o loop,subvolid=5 "$fixture/shared.btrfs" "$top"
device=$(findmnt -nr -o SOURCE --mountpoint "$top")
[[ "$device" =~ ^/dev/loop[0-9]+$ ]]
uuid=$(blkid -p -s UUID -o value "$device")
[[ "$uuid" =~ ^[0-9a-f-]{36}$ ]]
btrfs subvolume create "$top/@home"
printf 'preserve other subvolume\n' > "$top/@home/foreign"
other_hash=$(sha256sum -- "$top/@home/foreign")
"$tool" swap init-btrfs-subvolume "$uuid" | grep -F 'No changes made'
[[ ! -e "$top/@steamos-toolbox-swap" ]]
if "$tool" swap init-btrfs-subvolume 00000000-0000-0000-0000-000000000000 --apply; then exit 1; fi
[[ ! -e "$top/@steamos-toolbox-swap" ]]
mkdir "$top/@steamos-toolbox-swap"
printf 'foreign path\n' > "$top/@steamos-toolbox-swap/unrelated"
if "$tool" swap init-btrfs-subvolume "$uuid" --apply; then exit 1; fi
[[ $(cat "$top/@steamos-toolbox-swap/unrelated") == 'foreign path' ]]
rm "$top/@steamos-toolbox-swap/unrelated"
rmdir "$top/@steamos-toolbox-swap"
# Simulate a private staging directory left behind by an interrupted command.
mkdir -m 700 "$top/.steamos-toolbox-subvolume-oldstage"
btrfs subvolume create "$top/.steamos-toolbox-subvolume-oldstage/staged"
before_fstab=$(sha256sum /etc/fstab)
init=$("$tool" swap init-btrfs-subvolume "$uuid" --apply)
entry="UUID=$uuid $target btrfs subvol=/@steamos-toolbox-swap,nodev,nosuid,noexec,nofail 0 0"
grep -Fx "$entry" <<< "$init"
[[ $(stat -c '%a:%u:%i' "$top/@steamos-toolbox-swap") == 700:0:256 ]]
[[ $(sha256sum /etc/fstab) == "$before_fstab" ]]
[[ -d "$top/.steamos-toolbox-subvolume-oldstage/staged" ]]
if "$tool" swap init-btrfs-subvolume "$uuid" --apply; then exit 1; fi
echo 'Shared Btrfs first-use provisioning passed: correct filesystem, private new subvolume, no adoption or automatic mount registration.'
mount -t btrfs -o subvol=/@steamos-toolbox-swap,nodev,nosuid,noexec "$device" "$target"
chmod 700 "$target"
config() { printf 'UUID=%s %s btrfs defaults,subvol=%s 0 0\n' "$1" "$target" "$2"; }
fail_subvol() { if "$tool" swap prepare-btrfs-subvolume 1g --apply; then exit 1; fi; [[ ! -e "$swap" ]]; }
fail_subvol
config 00000000-0000-0000-0000-000000000000 /@steamos-toolbox-swap > /etc/fstab
fail_subvol
config "$uuid" /@home > /etc/fstab
fail_subvol
config "$uuid" /@steamos-toolbox-swap > /etc/fstab
config "$uuid" /@steamos-toolbox-swap >> /etc/fstab
fail_subvol
config "$uuid" /@steamos-toolbox-swap > /etc/fstab
if "$tool" swap prepare-btrfs 1g --apply; then exit 1; fi
"$tool" swap prepare-btrfs-subvolume 1g --apply
[[ $(stat -c '%a:%s' "$swap") == '600:1073741824' ]]
[[ $(btrfs inspect-internal map-swapfile -r "$swap") =~ ^[0-9]+$ ]]
config "$uuid" /@home > /etc/fstab
if "$tool" swap arm --apply; then exit 1; fi
[[ ! -e "$wants" ]]
config "$uuid" /@steamos-toolbox-swap > /etc/fstab
"$tool" swap arm --apply
[[ $(readlink "$wants") == "../$unit" ]]
"$tool" swap rollback --apply
[[ ! -L "$wants" && -f "$swap" ]]
[[ $(sha256sum -- "$top/@home/foreign") == "$other_hash" ]]
swap_state | cmp "$fixture/live-swaps-before" -
printf 'shared Btrfs: isolated subvolume preparation, exact boot mount check, arm and rollback passed; unrelated data and live swap unchanged.\n'

# Retest the same actual swap file using only the managed boot mount record.
mountunit="/etc/systemd/system/$(systemd-escape --path --suffix=mount "$target")"
subvolid=$(btrfs inspect-internal rootid "$target")
[[ "$subvolid" =~ ^[0-9]+$ ]]
if "$tool" swap register-btrfs-mount "$uuid" --apply; then exit 1; fi
printf '# retain unrelated site fstab bytes\n' > /etc/fstab
fstab_before=$(sha256sum /etc/fstab)
"$tool" swap register-btrfs-mount "$uuid" | grep -F 'No changes made'
[[ ! -e "$mountunit" ]]
if "$tool" swap register-btrfs-mount 00000000-0000-0000-0000-000000000000 --apply; then exit 1; fi
printf 'foreign unit\n' > "$mountunit"
if "$tool" swap register-btrfs-mount "$uuid" --apply; then exit 1; fi
[[ $(cat "$mountunit") == 'foreign unit' ]]
rm "$mountunit"
"$tool" swap register-btrfs-mount "$uuid" --apply
grep -Fx "What=/dev/disk/by-uuid/$uuid" "$mountunit"
grep -Fx "Where=$target" "$mountunit"
grep -Fx "Options=subvolid=$subvolid,nodev,nosuid,noexec" "$mountunit"
managed_hash=$(sha256sum "$mountunit")
"$tool" swap register-btrfs-mount "$uuid" --apply
[[ $(sha256sum "$mountunit") == "$managed_hash" ]]
[[ ! -e "/etc/systemd/system/local-fs.target.wants/${mountunit##*/}" && ! -L "$wants" ]]
# Demonstrate that the exact numeric selector mounts the same swap file.
umount "$target"
mount -t btrfs -o "subvolid=$subvolid,nodev,nosuid,noexec" "$device" "$target"
[[ $(btrfs inspect-internal rootid "$target") == "$subvolid" && -f "$swap" ]]
cp "$mountunit" "$fixture/expected-mount"
mkdir "$mountunit.d"
if "$tool" swap arm --apply; then exit 1; fi
rmdir "$mountunit.d"
sed -i "s/subvolid=$subvolid,/subvolid=$((subvolid + 1)),/" "$mountunit"
if "$tool" swap arm --apply; then exit 1; fi
if "$tool" swap rollback-btrfs-mount "$uuid" --apply; then exit 1; fi
# A rollback must reject arbitrary changes to recognized unit bytes.
printf '# foreign edit\n' >> "$mountunit"
if "$tool" swap rollback-btrfs-mount "$uuid" --apply; then exit 1; fi
cp "$fixture/expected-mount" "$mountunit"
"$tool" swap arm --apply
[[ -L "$wants" ]]
if "$tool" swap rollback-btrfs-mount "$uuid" --apply; then exit 1; fi
"$tool" swap rollback --apply
"$tool" swap rollback-btrfs-mount "$uuid" --apply
[[ ! -e "$mountunit" && ! -L "$wants" && -f "$swap" ]]
findmnt -nr --mountpoint "$target" > /dev/null
if "$tool" swap arm --apply; then exit 1; fi
[[ $(sha256sum /etc/fstab) == "$fstab_before" ]]
[[ $(sha256sum -- "$top/@home/foreign") == "$other_hash" ]]
swap_state | cmp "$fixture/live-swaps-before" -
echo 'Shared Btrfs managed mount: numeric subvolume binding, competing routes rejected, staged boot and rollback verified; fstab, current mount and live swap unchanged.'

FIXTURE
