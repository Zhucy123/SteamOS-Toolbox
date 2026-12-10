#!/usr/bin/env bash
# Read and stage in synthetic /etc. Never invoke systemd-sysctl or write /proc/sys.
set -euo pipefail
[[ $# == 1 && ${GITHUB_ACTIONS:-} == true && $(id -u) != 0 ]]
tool=$(realpath "$1")
[[ "$tool" == "$(realpath "$GITHUB_WORKSPACE")/target/release/steamos-toolbox-admin" ]]
sudo unshare --mount --propagation private bash -s -- "$tool" <<'FIXTURE'
set -euo pipefail
tool=$1
paths=()
cleanup() {
  for (( i=${#paths[@]}-1; i>=0; i-- )); do umount "${paths[$i]}" || true; done
}
trap cleanup EXIT
for dir in /etc/sysctl.d /run/sysctl.d /usr/lib/sysctl.d /usr/local/lib/sysctl.d; do
  [[ -d "$dir" ]] || continue
  mount -t tmpfs -o mode=0755,uid=0,gid=0,nodev,nosuid,noexec tmpfs "$dir"
  paths+=("$dir")
done
[[ "${paths[0]:-}" == /etc/sysctl.d ]]
if [[ -f /etc/sysctl.conf && ! -L /etc/sysctl.conf ]]; then
  install -o root -g root -m 0644 /dev/null /etc/sysctl.d/.legacy
  mount --bind /etc/sysctl.d/.legacy /etc/sysctl.conf
  paths+=(/etc/sysctl.conf)
fi
vm() { for key in swappiness vfs_cache_pressure page-cluster dirty_background_ratio dirty_ratio; do cat "/proc/sys/vm/$key"; done; }
before=$(vm)
file=/etc/sysctl.d/90-steamos-toolbox-cryo.conf
printf 'vm.dirty_bytes=4096\n' > /etc/sysctl.d/10-fixture.conf
error=$("$tool" cryo-memory stage --apply 2>&1) && exit 1
grep -F 'conflicting VM override' <<< "$error"
[[ ! -e "$file" ]]
printf 'kernel.printk=4\n' > /etc/sysctl.d/10-fixture.conf
"$tool" cryo-memory stage --apply
[[ $(stat -c '%u:%a' "$file") == "0:644" ]]
"$tool" cryo-memory stage --print-config | cmp - "$file"
systemd-analyze cat-config sysctl.d | grep -Fx 'vm.dirty_ratio=50'
cp "$file" /etc/sysctl.d/.original
printf '# changed outside Toolbox\n' >> "$file"
! "$tool" cryo-memory rollback --apply
grep -Fx '# changed outside Toolbox' "$file"
mv /etc/sysctl.d/.original "$file"
"$tool" cryo-memory rollback --apply
[[ ! -e "$file" && $(cat /etc/sysctl.d/10-fixture.conf) == kernel.printk=4 ]]
[[ "$before" == "$(vm)" ]]
echo 'Cryo profile: real administrator entry point, conflict guard and scoped rollback passed; running VM values unchanged.'
FIXTURE
