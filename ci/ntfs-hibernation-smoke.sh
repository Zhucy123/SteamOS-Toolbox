#!/usr/bin/env bash
# An entirely new NTFS image, containing only a synthetic hibernation marker.
set -euo pipefail
[[ $# == 1 && $(id -u) != 0 && ${GITHUB_ACTIONS:-} == true && -n ${RUNNER_TEMP:-} ]]
binary=$(realpath "$1")
workspace=$(realpath "$GITHUB_WORKSPACE")
relative=${binary#"$workspace"/}
pattern='^target/debug/(deps|build/steamdeck-toolbox/[a-f0-9]+/out)/steamdeck_toolbox-[a-f0-9]+$'
[[ "$relative" =~ $pattern && -f "$binary" && -x "$binary" ]]
base=$(mktemp -d "$RUNNER_TEMP/toolbox-ntfs-hiber.XXXXXXXX")
trap 'rm -rf -- "$base"' EXIT
truncate -s 32M "$base/fresh.img"
mkntfs -F -Q -s 512 "$base/fresh.img" >/dev/null 2>&1
printf 'HIBRsynthetic test marker, not a Windows memory image\n' > "$base/marker"
ntfscp -f "$base/fresh.img" "$base/marker" /hiberfil.sys
mkdir "$base/mounted"
hash=$(sha256sum "$base/fresh.img")
sudo unshare --mount --propagation private bash -s -- "$base" "$binary" "$RUNNER_TEMP" <<'FIXTURE'
set -euo pipefail
base=$1
runner=$2
temp=$3
trap 'umount "$base/mounted" 2>/dev/null || true' EXIT
if ! mount -i -t ntfs3 -o loop,ro,nodev,nosuid,noexec "$base/fresh.img" "$base/mounted"; then
  mount -t ntfs-3g -o loop,ro,norecover,nodev,nosuid,noexec "$base/fresh.img" "$base/mounted"
fi
env "GITHUB_ACTIONS=true" "RUNNER_TEMP=$temp" "TOOLBOX_TEST_NTFS_HIBER_MOUNT=$base/mounted"   "$runner" ntfs_hiber::tests::synthetic_marker_on_real_read_only_ntfs --exact --ignored --nocapture
FIXTURE
[[ $(sha256sum "$base/fresh.img") == "$hash" ]]
printf 'Real read-only NTFS image: synthetic hibernation marker detected; image unchanged.\n'
