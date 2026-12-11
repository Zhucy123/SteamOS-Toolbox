#!/usr/bin/env bash
# Runs the packaged privileged helper only INSIDE a diskless, networkless VM.
# The VM contains test unit metadata and a sleeping stand-in, never Decky.
set -euo pipefail
[[ $# == 1 && $(id -u) != 0 && ${GITHUB_ACTIONS:-} == true && -n ${RUNNER_TEMP:-} ]]
admin=$(realpath "$1")
workspace=$(realpath "$GITHUB_WORKSPACE")
[[ "$admin" == "$workspace"/target/release/steamos-toolbox-admin ]]
work=$(mktemp -d "$RUNNER_TEMP/decky-retirement-vm.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
root="$work/initramfs"
mkdir -p "$root"/{dev,etc/systemd/system,home/fixture/homebrew/services,proc,run,sys,usr/bin,usr/lib/systemd}
install -m755 "$(command -v busybox)" "$root/usr/bin/busybox"
if ldd "$root/usr/bin/busybox" 2>/dev/null | grep -q '=>'; then
  echo 'A static BusyBox is required.' >&2
  exit 1
fi
ln -s usr/bin "$root/bin"
for util in sh mount umount mkdir chmod stat awk grep cat cmp rm ln poweroff sleep ls; do
  ln -s busybox "$root/usr/bin/$util"
done
copy_binary() {
  local src=$1 dest=$2
  install -m755 "$src" "$root/$dest"
  while IFS= read -r lib; do
    [[ "$lib" == /* && -f "$lib" ]] || exit 1
    cp -L --parents "$lib" "$root"
  done < <(LC_ALL=C ldd "$src" | awk '$2 == "=>" {print $3} $1 ~ /^\// {print $1}')
}
copy_binary "$admin" usr/bin/steamos-toolbox-admin
copy_binary /usr/bin/systemctl usr/bin/systemctl
if [[ -x /usr/lib/systemd/systemd ]]; then systemd=/usr/lib/systemd/systemd; else systemd=/lib/systemd/systemd; fi
copy_binary "$systemd" usr/lib/systemd/systemd
cat > "$root/etc/passwd" <<'PASSWD'
root:x:0:0:root:/root:/bin/sh
fixture:x:1000:1000:Fixture:/home/fixture:/bin/sh
PASSWD
cat > "$root/etc/group" <<'GROUP'
root:x:0:
fixture:x:1000:
GROUP
printf 'NAME="Toolbox Decky guest"\nID=toolbox-decky-guest\n' > "$root/etc/os-release"
printf '72c5080d559b4008a15e2642f633534a\n' > "$root/etc/machine-id"
# The exact installed service intentionally keeps systemd's implicit
# dependencies. In a diskless initramfs, provide only empty target
# units instead of changing that fixture or copying host boot services.
for target in sysinit basic shutdown network multi-user; do
  printf '[Unit]\nDescription=Isolated fixture target %s\nDefaultDependencies=no\n' "$target" \
    > "$root/etc/systemd/system/$target.target"
done
cat > "$root/etc/systemd/system/toolbox-decky-fixture.target" <<'TARGET'
[Unit]
Description=Toolbox Decky retirement fixture target
DefaultDependencies=no
Wants=toolbox-decky-fixture.service
After=toolbox-decky-fixture.service
TARGET
cat > "$root/etc/systemd/system/toolbox-decky-fixture.service" <<'SERVICE'
[Unit]
Description=Toolbox Decky retirement checks
DefaultDependencies=no
[Service]
Type=oneshot
ExecStart=/bin/sh /fixture
StandardOutput=tty
StandardError=tty
TTYPath=/dev/console
SERVICE
cat > "$root/etc/systemd/system/plugin_loader.service" <<'UNIT'
[Unit]
Description=SteamDeck Plugin Loader
After=network.target
[Service]
Type=simple
User=root
Restart=always
KillMode=process
TimeoutStopSec=15
ExecStart=/home/fixture/homebrew/services/PluginLoader
WorkingDirectory=/home/fixture/homebrew/services
Environment=UNPRIVILEGED_PATH=/home/fixture/homebrew
Environment=PRIVILEGED_PATH=/home/fixture/homebrew
Environment=LOG_LEVEL=INFO
[Install]
WantedBy=multi-user.target
UNIT
cp "$root/etc/systemd/system/plugin_loader.service" "$root/original.service.fixture"
printf 'nonexecutable placeholder, never Decky\n' > "$root/home/fixture/homebrew/services/PluginLoader"
chmod 644 "$root/home/fixture/homebrew/services/PluginLoader"
cp "$root/home/fixture/homebrew/services/PluginLoader" "$root/original.loader.fixture"
cat > "$root/init" <<'INIT'
#!/bin/sh
set -eu
export PATH=/usr/bin
mount -t devtmpfs devtmpfs /dev
mount -t proc proc /proc
mount -t sysfs sysfs /sys
exec /usr/lib/systemd/systemd --unit=toolbox-decky-fixture.target
INIT
cat > "$root/fixture" <<'CHECK'
#!/bin/sh
set -eu
export PATH=/usr/bin
trap 'echo TOOLBOX_DECKY_SYSTEMD_TEST_FAILED; poweroff -f' EXIT
test "$(cat /proc/1/comm)" = systemd
test ! -x /home/fixture/homebrew/services/PluginLoader
unit=plugin_loader.service
path="/etc/systemd/system/$unit"
parked="/etc/systemd/system/.steamos-toolbox-decky-retired/$unit"
systemctl show "$unit" -p LoadState -p ActiveState -p UnitFileState >/run/decky-before
grep -Fx 'LoadState=loaded' /run/decky-before
grep -Fx 'ActiveState=inactive' /run/decky-before
grep -Fx 'UnitFileState=disabled' /run/decky-before
mkdir -m755 "$path.d"
printf '[Service]\nRestartSec=1\n' > "$path.d/fixture.conf"
systemctl daemon-reload
if steamos-toolbox-admin decky-legacy park fixture --apply; then exit 1; fi
cmp "$path" /original.service.fixture
test ! -e "$parked"
rm -r "$path.d"
systemctl daemon-reload
# Test the stop against a single harmless real process in its actual systemd cgroup.
loader=/home/fixture/homebrew/services/PluginLoader
before=/etc/systemd/system/.steamos-toolbox-decky-quiesced
printf '#!/bin/sh\nexec /usr/bin/sleep 300\n' > "$loader"
chmod 755 "$loader"
systemctl enable "$unit"
systemctl start "$unit"
systemctl is-active --quiet "$unit"
test "$(systemctl is-enabled "$unit")" = enabled
steamos-toolbox-admin decky-legacy quiesce fixture
systemctl is-active --quiet "$unit"
test ! -e "$before"
# An overridden unit must refuse to stop; its live process stays running.
mkdir -m755 "$path.d"
printf '[Service]\nRestartSec=1\n' > "$path.d/fixture.conf"
systemctl daemon-reload
if steamos-toolbox-admin decky-legacy quiesce fixture --apply; then exit 1; fi
systemctl is-active --quiet "$unit"
test ! -e "$before"
rm -r "$path.d"
systemctl daemon-reload
if ! steamos-toolbox-admin decky-legacy quiesce fixture --apply; then
  systemctl show --all "$unit" -p Names -p ControlGroup -p Job -p KillMode -p RequiredBy \
    -p RequisiteOf -p BoundBy -p ConsistsOf -p PropagatesStopTo -p TriggeredBy -p OnFailure -p OnSuccess || :
  cat /sys/fs/cgroup/system.slice/plugin_loader.service/cgroup.procs || :
  exit 1
fi
test "$(systemctl show "$unit" -p ActiveState --value)" = inactive
test "$(systemctl is-enabled "$unit")" = enabled
test -L "/etc/systemd/system/multi-user.target.wants/$unit"
cmp "$path" /original.service.fixture
cmp "$before/$unit" /original.service.fixture
grep -Fx 'ActiveState=active' "$before/before.state"
grep -Fx 'UnitFileState=enabled' "$before/before.state"
test "$(stat -c '%u:%g:%a' "$before")" = 0:0:700
echo TOOLBOX_DECKY_QUIESCE_TEST_PASSED
# Refuse an unexpected second enablement entry, then archive precisely the supported link.
wants="/etc/systemd/system/multi-user.target.wants/$unit"
other=/etc/systemd/system/fixture-extra.target.requires
boot_backup=/etc/systemd/system/.steamos-toolbox-decky-boot-link
steamos-toolbox-admin decky-legacy retire-boot-link fixture
test -L "$wants"
test ! -e "$boot_backup"
mkdir -m755 "$other"
ln -s "$path" "$other/$unit"
if steamos-toolbox-admin decky-legacy retire-boot-link fixture --apply; then exit 1; fi
test -L "$wants"
test -L "$other/$unit"
test ! -e "$boot_backup"
rm -r "$other"
if ! steamos-toolbox-admin decky-legacy retire-boot-link fixture --apply; then
  systemctl show -p UnitPath --value || :
  systemctl show "$unit" -p WantedBy -p UnitFileState -p ActiveState || :
  systemctl --root=/ is-enabled "$unit" || :
  ls -l "$wants" || :
  exit 1
fi
test ! -L "$wants"
test -L "$boot_backup/enabled.link"
cmp "$boot_backup/$unit" /original.service.fixture
cmp "$path" /original.service.fixture
test "$(stat -c '%u:%g:%a' "$boot_backup")" = 0:0:700
test "$(systemctl --root=/ is-enabled "$unit")" = disabled
test "$(systemctl show "$unit" -p ActiveState --value)" = inactive
echo TOOLBOX_DECKY_BOOT_LINK_TEST_PASSED
# Only the guest test asks systemd to refresh, to verify the next step.
systemctl daemon-reload
cat /original.loader.fixture > "$loader"
chmod 644 "$loader"
steamos-toolbox-admin decky-legacy park fixture
cmp "$path" /original.service.fixture
if ! steamos-toolbox-admin decky-legacy park fixture --apply; then
  systemctl show --all "$unit" -p LoadState -p ActiveState -p SubState -p UnitFileState \
    -p FragmentPath -p DropInPaths -p NeedDaemonReload -p User -p MainPID -p ControlPID \
    -p ExecCondition -p ExecStart -p ExecStartPre -p ExecStartPost -p ExecReload -p ExecStop -p ExecStopPost || :
  exit 1
fi
test ! -e "$path"
cmp "$parked" /original.service.fixture
cmp /home/fixture/homebrew/services/PluginLoader /original.loader.fixture
test "$(stat -c '%u:%g:%a' "/etc/systemd/system/.steamos-toolbox-decky-retired")" = 0:0:700
# Guest test explicitly refreshes its system manager; the production command does not.
systemctl daemon-reload
systemctl show --all "$unit" -p LoadState > /run/decky-after || :
grep -Fx 'LoadState=not-found' /run/decky-after
echo TOOLBOX_DECKY_SYSTEMD_TEST_PASSED
trap - EXIT
poweroff -f
CHECK
chmod 755 "$root/init"
(cd "$root" && find . -print0 | cpio --null --quiet --owner=0:0 -o -H newc | gzip -n > "$work/guest.cpio.gz")
kernel=$(uname -r)
[[ "$kernel" =~ ^[0-9A-Za-z.+_-]+$ ]]
sudo install -m644 -o "$(id -u)" -g "$(id -g)" "/boot/vmlinuz-$kernel" "$work/kernel"
log="$RUNNER_TEMP/decky-retirement-vm.log"
timeout 120 qemu-system-x86_64 -machine q35 -accel tcg,thread=single -m 768 -smp 1 \
  -nodefaults -no-reboot -display none -serial stdio -nic none \
  -kernel "$work/kernel" -initrd "$work/guest.cpio.gz" \
  -append 'console=ttyS0 rdinit=/init panic=1 apparmor=0 systemd.log_target=console systemd.show_status=1 systemd.unified_cgroup_hierarchy=1' >"$log" 2>&1 || {
    tail -120 "$log" >&2
    exit 1
  }
tail -100 "$log"
grep -Fxq 'TOOLBOX_DECKY_SYSTEMD_TEST_PASSED' <(tr -d '\r' <"$log")
grep -Fxq 'TOOLBOX_DECKY_QUIESCE_TEST_PASSED' <(tr -d '\r' <"$log")
grep -Fxq 'TOOLBOX_DECKY_BOOT_LINK_TEST_PASSED' <(tr -d '\r' <"$log")
if grep -q 'TOOLBOX_DECKY_SYSTEMD_TEST_FAILED' "$log"; then exit 1; fi
