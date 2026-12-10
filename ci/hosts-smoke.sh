#!/usr/bin/env bash
# Run only on a CI runner and mount a synthetic /etc in a private namespace.
set -euo pipefail
[[ $# == 1 && -v GITHUB_ACTIONS && -v GITHUB_WORKSPACE ]]
[[ "$GITHUB_ACTIONS" == true && -n "$GITHUB_WORKSPACE" ]]
tool=$(readlink -f "$1")
[[ "$tool" == "$GITHUB_WORKSPACE/target/release/steamos-toolbox-admin" ]]
sudo unshare --mount --propagation private bash -s -- "$tool" <<'FIXTURE'
set -euo pipefail
tool=$1
mount -t tmpfs -o mode=0755,uid=0,gid=0,nodev,nosuid,noexec tmpfs /etc
trap 'umount /etc' EXIT
printf '127.0.0.1 localhost\r\n192.0.2.1 s.team local.lan # keep\r\n' > /etc/hosts
chmod 0640 /etc/hosts
printf '127.0.0.1 localhost\r\n192.0.2.1 local.lan # keep\r\n' > /etc/expected
cp /etc/hosts /etc/original
before=$(stat -c '%i:%u:%g:%a' /etc/hosts)
"$tool" hosts clean
cmp /etc/original /etc/hosts
test ! -e /etc/.steamos-toolbox-hosts
"$tool" hosts clean --apply
cmp /etc/expected /etc/hosts
test "$(stat -c '%u:%g:%a' /etc/hosts)" = '0:0:640'
test "$(stat -c '%u:%a' /etc/.steamos-toolbox-hosts)" = '0:700'
cmp /etc/original /etc/.steamos-toolbox-hosts/other-hosts
printf '# outside edit\n' >> /etc/hosts
if "$tool" hosts rollback --apply; then
  echo 'Rollback adopted an outside edit.' >&2
  exit 1
fi
grep -Fx '# outside edit' /etc/hosts
cat /etc/expected > /etc/hosts
"$tool" hosts rollback --apply
cmp /etc/original /etc/hosts
test "$(stat -c '%i:%u:%g:%a' /etc/hosts)" = "$before"
"$tool" hosts clean --apply
cmp /etc/expected /etc/hosts
"$tool" hosts rollback --apply
cmp /etc/original /etc/hosts
cp /etc/hosts /etc/foreign-mounted
mount --bind /etc/foreign-mounted /etc/hosts
trap 'umount /etc/hosts; umount /etc' EXIT
error=$("$tool" hosts clean --apply 2>&1) && exit 1
grep -F 'Mounted /etc/hosts is not managed' <<< "$error"
cmp /etc/original /etc/foreign-mounted
echo 'Synthetic hosts: exact scoped apply, refusal of outside changes, rollback and reapply passed.'
FIXTURE
