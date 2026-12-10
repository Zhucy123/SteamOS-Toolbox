#!/usr/bin/env bash
# Run the production helper in a throwaway OVMF guest. No host disk or efivarfs
# is passed through. Only the new GPT image and a private VARS copy are writable.
set -euo pipefail
[[ $# == 3 && $(id -u) != 0 && ${GITHUB_ACTIONS:-} == true && -n ${RUNNER_TEMP:-} ]]
app=$(realpath "$1")
admin=$(realpath "$2")
archive=$(realpath "$3")
workspace=$(realpath "$GITHUB_WORKSPACE")
[[ "$app" == "$workspace"/target/release/steamos-toolbox && "$admin" == "$workspace"/target/release/steamos-toolbox-admin ]]
work=$(mktemp -d "$RUNNER_TEMP/toolbox-order-vm.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
export HOME="$work/home"
mkdir -m 700 "$HOME"
"$app" --action clover-release-stage "$archive" --apply
release=$(find "$HOME/.steamos-toolbox-drafts" -maxdepth 1 -type d -name 'clover-release-*' -print)
[[ -f "$release/CLOVERX64.efi" ]]
image="$work/esp-gpt.img"
fat="$work/esp-fat.img"
disk_uuid=15050b6c-c28e-49c9-9080-1b7a81dd1ca8
part_uuid=7ae05710-01b7-41e5-acab-e0bdd04174a7
truncate -s 96M "$image"
truncate -s 64M "$fat"
sfdisk --quiet "$image" <<TABLE
label: gpt
label-id: $disk_uuid
unit: sectors
start=2048, size=131072, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=$part_uuid
TABLE
mkfs.vfat -F 32 "$fat" >/dev/null
mmd -i "$fat" ::/EFI ::/EFI/CLOVER ::/EFI/SteamOS
mcopy -i "$fat" "$release/CLOVERX64.efi" ::/EFI/CLOVER/CLOVERX64.efi
printf 'not a bootable file, only firmware path evidence\n' > "$work/steam.efi"
mcopy -i "$fat" "$work/steam.efi" ::/EFI/SteamOS/steam.efi
dd if="$fat" of="$image" bs=512 seek=2048 conv=notrunc,fsync status=none

root="$work/initramfs"
mkdir -p "$root"/{dev,proc,sys,run,esp,var/lib,bin,modules}
chmod 755 "$root/var" "$root/var/lib"
install -m 755 "$(command -v busybox)" "$root/bin/busybox"
if ldd "$root/bin/busybox" 2>/dev/null | grep -q '=>'; then
  echo 'A static BusyBox is required.' >&2
  exit 1
fi
for util in sh mount mkdir chmod stat awk grep cat cmp insmod poweroff sleep; do
  ln -s busybox "$root/bin/$util"
done
copy_binary() {
  local exe=$1 dest=$2
  install -m 755 "$exe" "$root/bin/$dest"
  while IFS= read -r lib; do
    [[ "$lib" == /* && -f "$lib" ]] || exit 1
    cp -L --parents "$lib" "$root"
  done < <(LC_ALL=C ldd "$exe" | awk '$2 == "=>" {print $3} $1 ~ /^\// {print $1}')
}
copy_binary "$admin" helper
copy_binary "$(command -v efibootmgr)" efibootmgr
kernel=$(uname -r)
[[ "$kernel" =~ ^[0-9A-Za-z.+_-]+$ && -d /lib/modules/$kernel ]]
sudo install -m 644 -o "$(id -u)" -g "$(id -g)" "/boot/vmlinuz-$kernel" "$work/kernel"
for driver in efivarfs virtio_pci virtio_blk nls_cp437 nls_iso8859-1 vfat; do
  modprobe -S "$kernel" --show-depends "$driver" > "$work/modules"
  while read -r op path _; do
    [[ "$op" == insmod ]] || continue
    [[ "$path" == /lib/modules/"$kernel"/* || "$path" == /usr/lib/modules/"$kernel"/* ]]
    name=${path##*/}
    name=${name%.zst}
    name=${name%.xz}
    [[ "$name" =~ ^[A-Za-z0-9_.-]+\.ko$ ]]
    [[ ! -e "$root/modules/$name" ]] || continue
    case "$path" in
      *.zst) zstd -q -d -c -- "$path" > "$root/modules/$name" ;;
      *.xz) xz -d -c -- "$path" > "$root/modules/$name" ;;
      *) cp "$path" "$root/modules/$name" ;;
    esac
    printf 'insmod /modules/%s\n' "$name" >> "$root/module-list"
  done < "$work/modules"
done
touch "$root/module-list"
cat > "$root/init" <<'GUEST'
#!/bin/sh
set -eu
export PATH=/bin
trap 'echo TOOLBOX_UEFI_TEST_FAILED; poweroff -f' EXIT
mount -t devtmpfs devtmpfs /dev
mount -t proc proc /proc
mount -t sysfs sysfs /sys
. /module-list
mount -t efivarfs efivarfs /sys/firmware/efi/efivars
for _ in 1 2 3 4 5; do
  test ! -b /dev/vda1 || break
  sleep 1
done
test -b /dev/vda1
mount -t vfat -o ro,codepage=437,iocharset=iso8859-1 /dev/vda1 /esp
test -f /esp/EFI/CLOVER/CLOVERX64.efi
mkdir -p /run/udev/data
major=$(printf '%d' "0x$(stat -c '%t' /dev/vda1)")
minor=$(printf '%d' "0x$(stat -c '%T' /dev/vda1)")
cat > "/run/udev/data/b$major:$minor" <<'UDEV'
E:ID_PART_ENTRY_SCHEME=gpt
E:ID_PART_ENTRY_TYPE=c12a7328-f81f-11d2-ba4b-00a0c93ec93b
E:ID_PART_ENTRY_UUID=7ae05710-01b7-41e5-acab-e0bdd04174a7
UDEV
efibootmgr -c -d /dev/vda -p 1 -L 'Toolbox fixture SteamOS' -l '\EFI\SteamOS\steam.efi'
efibootmgr -c -d /dev/vda -p 1 -L 'Toolbox fixture Clover' -l '\EFI\CLOVER\CLOVERX64.efi'
steam=$(efibootmgr | awk '/Toolbox fixture SteamOS/ {print substr($1,5,4)}')
clover=$(efibootmgr | awk '/Toolbox fixture Clover/ {print substr($1,5,4)}')
test -n "$steam" && test -n "$clover" && test "$steam" != "$clover"
efibootmgr -o "$steam,$clover"
efibootmgr -n "$steam"
guid=8be4df61-93ca-11d2-aa0d-00e098032b8c
root=/sys/firmware/efi/efivars
cat "$root/BootOrder-$guid" > /run/bootorder-before
cat "$root/BootNext-$guid" > /run/bootnext-before
cat "$root/Boot$clover-$guid" > /run/clover-before
cat "$root/Boot$steam-$guid" > /run/steam-before
test "$(stat -c '%u:%g:%a' /var/lib)" = 0:0:755
helper clover-order first /esp --apply
efibootmgr | grep -F "BootOrder: $clover,$steam"
cmp "/run/bootnext-before" "$root/BootNext-$guid"
cmp "/run/clover-before" "$root/Boot$clover-$guid"
cmp "/run/steam-before" "$root/Boot$steam-$guid"
helper clover-order rollback --apply
cmp "/run/bootorder-before" "$root/BootOrder-$guid"
cmp "/run/bootnext-before" "$root/BootNext-$guid"
cmp "/run/clover-before" "$root/Boot$clover-$guid"
cmp "/run/steam-before" "$root/Boot$steam-$guid"
test ! -e /var/lib/steamos-toolbox-uefi/boot-order-v1.json
echo TOOLBOX_UEFI_TEST_PASSED
trap - EXIT
poweroff -f
GUEST
chmod 755 "$root/init"
# cpio otherwise preserves the unprivileged runner UID in the guest, where
# the real helper correctly rejects an administrator state parent not owned by root.
(cd "$root" && find . -print0 | cpio --null --quiet --owner=0:0 -o -H newc | gzip -n > "$work/guest.cpio.gz")
code=/usr/share/OVMF/OVMF_CODE_4M.secboot.fd
vars=/usr/share/OVMF/OVMF_VARS_4M.fd
test -r "$code" && test -r "$vars"
cp "$vars" "$work/vars.fd"
vm_log="$RUNNER_TEMP/clover-order-vm.log"
timeout 150 qemu-system-x86_64 -machine q35,smm=on -accel tcg,thread=single -m 768 -smp 1 \
  -global driver=cfi.pflash01,property=secure,value=on   -nodefaults -no-reboot -display none -serial stdio -nic none   -drive "if=pflash,format=raw,readonly=on,file=$code"   -drive "if=pflash,format=raw,file=$work/vars.fd"   -drive "if=virtio,format=raw,file=$image,readonly=on"   -kernel "$work/kernel" -initrd "$work/guest.cpio.gz"   -append 'console=ttyS0 rdinit=/init panic=1 apparmor=0' >"$vm_log" 2>&1 || {
    tail -120 "$vm_log" >&2
    exit 1
  }
tail -80 "$vm_log"
grep -q 'TOOLBOX_UEFI_TEST_PASSED' "$vm_log"
! grep -q 'TOOLBOX_UEFI_TEST_FAILED' "$vm_log"

# Reuse the CI runner's VM prerequisites for a second guest with no disks,
# no network and a separate systemd. No host paths enter either guest.
bash "$workspace/ci/decky-retirement-vm.sh" "$admin"
