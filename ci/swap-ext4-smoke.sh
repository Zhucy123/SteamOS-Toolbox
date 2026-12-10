#!/usr/bin/env bash
# CI-only check. Swaps are never activated, even in the private mount namespace.
set -euo pipefail
[[ $# == 1 && ${GITHUB_ACTIONS:-} == true && -n ${RUNNER_TEMP:-} ]]
binary=$(readlink -f "$1")
[[ "$binary" == "$GITHUB_WORKSPACE/target/release/steamos-toolbox-admin" ]]
fixture=$(mktemp -d "$RUNNER_TEMP/toolbox-swap.XXXXXXXX")
trap 'rm -rf -- "$fixture"' EXIT
mkdir "$fixture/system"
truncate -s 3G "$fixture/blank.ext4"
mkfs.ext4 -F -q "$fixture/blank.ext4"
sudo unshare --mount --propagation private bash -s -- "$fixture" "$binary" <<'FIXTURE'
set -euo pipefail
fixture=$1
tool=$2
[[ -f "$fixture/blank.ext4" && ! -L "$fixture/blank.ext4" ]]
mount -t ext4 -o loop,nodev,nosuid,noexec "$fixture/blank.ext4" /var/lib
trap 'umount /etc/systemd/system || true; umount /var/lib' EXIT
mount --bind "$fixture/system" /etc/systemd/system
# GHA may use transient systemd state; require it before invoking the real entry point.
test -d /run/systemd/system
cp /proc/swaps "$fixture/live-swaps-before"
toolbox="/var/lib/steamos_toolbox/ready/swapfile"
unit=$(systemd-escape --path --suffix=swap "$toolbox")
wants="/etc/systemd/system/swap.target.wants/$unit"
"$tool" swap prepare 1g --apply
test "$(stat -c '%a:%s' "$toolbox")" = "600:1073741824"
test "$(blkid -p -s TYPE -o value "$toolbox")" = swap
test ! -e "$wants"
"$tool" swap arm --apply
test "$(readlink "$wants")" = "../$unit"
grep -Fx "What=$toolbox" "/etc/systemd/system/$unit"
if "$tool" swap prepare 2g --apply; then
  echo "Existing slot should not be overwritten." >&2
  exit 1
fi
"$tool" swap rollback --apply
test ! -L "$wants"
test -f "$toolbox"
"$tool" swap arm --apply
test -L "$wants"
"$tool" swap rollback --apply
cmp "$fixture/live-swaps-before" /proc/swaps
echo 'ext4 image: real file, next-boot unit, rollback, and rearm passed; live swap unchanged.'
FIXTURE
