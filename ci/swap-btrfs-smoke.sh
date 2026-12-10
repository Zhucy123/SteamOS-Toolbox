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
sudo unshare --mount --propagation private bash -s -- "$fixture" "$tool" <<'FIXTURE'
set -euo pipefail
fixture=$1
tool=$2
target=/var/lib/steamos_toolbox
[[ -f "$fixture/blank.btrfs" && ! -L "$fixture/blank.btrfs" && -d /run/systemd/system ]]
cleanup() {
  umount /etc/fstab 2>/dev/null || true
  umount /etc/systemd/system 2>/dev/null || true
  umount "$target" 2>/dev/null || true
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
FIXTURE
