#!/usr/bin/env bash
# CI-only check. Swaps are never activated, even in the private mount namespace.
set -euo pipefail
[[ $# == 1 && ${GITHUB_ACTIONS:-} == true && -n ${RUNNER_TEMP:-} ]]
binary=$(readlink -f "$1")
[[ "$binary" == "$GITHUB_WORKSPACE/target/release/steamos-toolbox-admin" ]]
fixture=$(mktemp -d "$RUNNER_TEMP/toolbox-swap.XXXXXXXX")
trap 'rm -rf -- "$fixture"' EXIT
truncate -s 4G "$fixture/blank.ext4"
mkfs.ext4 -F -q "$fixture/blank.ext4"
sudo unshare --mount --propagation private bash -s -- "$fixture" "$binary" <<'FIXTURE'
set -euo pipefail
fixture=$1
tool=$2
[[ -f "$fixture/blank.ext4" && ! -L "$fixture/blank.ext4" ]]
mount -t ext4 -o loop,nodev,nosuid,noexec "$fixture/blank.ext4" /var/lib
# The production helper checks UID 0 on the entire unit directory. A bind
# from the runner's ordinary-user temp directory does not satisfy that check.
# tmpfs also keeps fixture-owned root files out of the runner's cleanup path.
trap 'umount /etc/fstab 2>/dev/null || true; umount /etc/systemd/system 2>/dev/null || true; umount /var/lib' EXIT
mount -t tmpfs -o mode=0755,uid=0,gid=0,nodev,nosuid,noexec tmpfs /etc/systemd/system
install -o root -g root -m 0644 /dev/null /etc/systemd/system/.fixture-fstab
mount --bind /etc/systemd/system/.fixture-fstab /etc/fstab
test "$(stat -c '%u:%a' /etc/systemd/system)" = "0:755"
test "$(stat -c '%u:%a' /etc/fstab)" = "0:644"
test "$(stat -c '%u:%a' /var/lib)" = "0:755"
# GHA may use transient systemd state; require it before invoking the real entry point.
test -d /run/systemd/system
# Used swap pages can change under ordinary CI load; compare activation
# identity, type, size and priority, not the volatile Used field.
swap_state() { awk 'NR > 1 { print $1, $2, $3, $5 }' /proc/swaps | LC_ALL=C sort; }
swap_state > "$fixture/live-swaps-before"
toolbox="/var/lib/steamos_toolbox/ready/swapfile"
unit=$(systemd-escape --path --suffix=swap "$toolbox")
wants="/etc/systemd/system/swap.target.wants/$unit"
error=$("$tool" swap prepare 16g --apply 2>&1) && exit 1
grep -F 'Not enough free space' <<< "$error"
"$tool" swap prepare 1g --apply
test "$(stat -c '%a:%s' "$toolbox")" = "600:1073741824"
test "$(blkid -p -s TYPE -o value "$toolbox")" = swap
test ! -L "$wants"
printf '%s none swap defaults 0 0\n' "$toolbox" > /etc/fstab
error=$("$tool" swap arm --apply 2>&1) && exit 1
grep -F 'already present in fstab' <<< "$error"
test ! -L "$wants"
test ! -e "/etc/systemd/system/$unit"
: > /etc/fstab
"$tool" swap arm --apply
test "$(readlink "$wants")" = "../$unit"
grep -Fx "What=$toolbox" "/etc/systemd/system/$unit"
error=$("$tool" swap prepare 1g --apply 2>&1) && exit 1
grep -F 'Existing swap state was not overwritten' <<< "$error"
"$tool" swap rollback --apply
test ! -L "$wants"
test -f "$toolbox"
# A change outside label, magic and UUID still invalidates the exact receipt.
dd if="$toolbox" of=/etc/systemd/system/.fixture-original-byte bs=1 skip=1100 count=1 status=none
# This offset is an unused, initially zero byte in the util-linux swap header.
test "$(od -An -tu1 /etc/systemd/system/.fixture-original-byte | tr -d ' ')" = 0
printf '\173' | dd of="$toolbox" bs=1 seek=1100 conv=notrunc status=none
error=$("$tool" swap arm --apply 2>&1) && exit 1
grep -F 'no foreign state was adopted' <<< "$error"
test ! -L "$wants"
dd if=/etc/systemd/system/.fixture-original-byte of="$toolbox" bs=1 seek=1100 conv=notrunc status=none
"$tool" swap arm --apply
test -L "$wants"
"$tool" swap rollback --apply
swap_state | cmp "$fixture/live-swaps-before" -
echo 'ext4 image: real file, next-boot unit, rollback, and rearm passed; live swap unchanged.'
FIXTURE
