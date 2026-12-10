#!/usr/bin/env bash
# The device itself is a NEW read-only loop backed only by a disposable FAT32
# file. No UDisks/polkit simulation and never passes a real system disk.
set -euo pipefail
[[ $# == 1 && ${GITHUB_ACTIONS:-} == true && -n ${RUNNER_TEMP:-} && $(id -u) != 0 ]]
bin=$(realpath "$1")
workspace=$(realpath "$GITHUB_WORKSPACE")
relative=${bin#"$workspace"/}
[[ "$relative" =~ ^target/debug/(deps|build/steamdeck-toolbox/[a-f0-9]+/out)/steamdeck_toolbox-[a-f0-9]+$ && -f "$bin" && -x "$bin" ]]
work=$(mktemp -d "$RUNNER_TEMP/toolbox-esp-capture.XXXXXXXX")
loop=''
trap 'if [[ "$loop" =~ ^/dev/loop[0-9]+$ ]]; then sudo losetup -d -- "$loop"; fi; rm -rf -- "$work"' EXIT
mkdir -m 700 "$work/home"
image="$work/source.img"
mkfs.vfat -C -F 32 -i 13572468 "$image" 65536 >/dev/null
sha256sum "$image" > "$work/source.sha"
loop=$(sudo losetup --find --read-only --show -- "$image")
[[ "$loop" =~ ^/dev/loop[0-9]+$ ]]
[[ $(sudo losetup --list --noheadings --raw --output BACK-FILE -- "$loop") == "$image" ]]
sudo python3 - "$loop" "$bin" "$work/home" "$(id -u)" "$(id -g)" <<'PY'
import fcntl, os, stat, struct, sys
device, executable, home, uid, gid = sys.argv[1:]
fd = os.open(device, os.O_RDONLY | os.O_EXCL | os.O_NOFOLLOW)
st = os.fstat(fd)
assert stat.S_ISBLK(st.st_mode) and os.major(st.st_rdev) == 7
assert struct.unpack("i", fcntl.ioctl(fd, 0x125e, bytes(4)))[0] == 1  # BLKROGET
os.set_inheritable(fd, True)
os.setgroups([])
os.setgid(int(gid))
os.setuid(int(uid))
os.execve(executable, [executable, "clover::image_device::tests::captures_real_read_only_loop_descriptor", "--exact", "--ignored", "--nocapture"], {"HOME": home, "GITHUB_ACTIONS": "true", "TOOLBOX_ESP_FIXTURE_FD":str(fd)})
PY
export HOME="$work/home"
output=$(find "$HOME/.steamos-toolbox-drafts" -type f -name ESP.img)
cmp -- "$image" "$output"
sha256sum --check "$work/source.sha"
echo 'Raw capture compared byte-for-byte with the original disposable read-only loop image; source unchanged.'
