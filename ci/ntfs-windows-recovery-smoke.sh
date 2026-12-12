#!/usr/bin/env bash
# Run only on Linux with a temporary HOME and mocked Windows storage commands.
set -euo pipefail
[[ $(uname -s) == Linux && $(id -u) != 0 && $# == 1 ]]
tool=$(realpath -e "$1")
here=$(cd "$(dirname "$0")" && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME=$scratch
mkdir "$HOME/System32"
cat > "$HOME/lsblk" <<'EOF'
#!/bin/sh
printf '%s\n' '{"blockdevices":[{"name":"sdx1","type":"part","fstype":"ntfs","uuid":"0123456789ABCDEF","partuuid":"12345678-1234-1234-1234-123456789abc","mountpoint":null}]}'
EOF
cat > "$HOME/System32/fsutil.exe" <<'EOF'
#!/bin/sh
[ "$*" = 'fsinfo ntfsinfo E:' ] || exit 2
printf 'NTFS Volume Serial Number : 0x%s\n' "$TEST_SERIAL"
printf 'Unrelated hex field : 0x0123456789ABCDEF\n'
EOF
chmod 700 "$HOME/lsblk" "$HOME/System32/fsutil.exe"
id='12345678-1234-1234-1234-123456789abc|0123456789ABCDEF'
run() { PATH="$HOME" "$tool" --action ntfs-windows-recovery "$@"; }
run "$id"
[[ ! -e "$HOME/.steamos-toolbox-drafts" ]]
if run "$id" --system --apply || run "${id/12345678-/99999999-}" --apply; then exit 1; fi
[[ ! -e "$HOME/.steamos-toolbox-drafts" ]]
run "$id" --apply
cd "$HOME"/.steamos-toolbox-drafts/ntfs-windows-*
sha256sum --strict -c SHA256SUMS
export SystemRoot="$HOME" SystemDrive=C: POWERSHELL_TELEMETRY_OPTOUT=1
pwsh -NoLogo -NoProfile -NonInteractive -File "$here/test_windows_recovery.ps1" "$PWD/Check-DataVolume.ps1"
