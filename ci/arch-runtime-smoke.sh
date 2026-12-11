#!/usr/bin/env bash
# Run inside a disposable official Arch runtime container with networking disabled.
set -euo pipefail
[[ $# == 2 && $(id -u) != 0 && $(uname -m) == x86_64 ]]
grep -Fx 'ID=arch' /etc/os-release
artifact=$(cd "$1" && pwd -P)
evidence=$(cd "$2" && pwd -P)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
shopt -s nullglob
archives=("$artifact"/steamos-toolbox-*-linux-x86_64.tar.gz)
[[ ${#archives[@]} == 1 ]]
archive=${archives[0]}
basename=${archive##*/}
[[ "$basename" =~ ^steamos-toolbox-[0-9]+\.[0-9]+\.[0-9]+(-beta\.[0-9]+)?-linux-x86_64\.tar\.gz$ ]]
mapfile -t sums < "$archive.sha256"
[[ ${#sums[@]} == 1 ]]
read -r hash name extra <<< "${sums[0]}"
[[ "$hash" =~ ^[a-fA-F0-9]{64}$ && "$name" == "$basename" && -z "$extra" ]]
(cd "$artifact" && printf '%s  %s\n' "$hash" "$name" | sha256sum --strict --check -)
mkdir "$work/unpacked"
# This is the exact package from the preceding trusted build on the same SHA.
tar --no-same-owner --no-same-permissions -xzf "$archive" -C "$work/unpacked"
desktop="$work/unpacked/${basename%.tar.gz}/steamos-toolbox"
[[ -f "$desktop" && ! -L "$desktop" && -x "$desktop" ]]
export HOME="$work/home" XDG_CONFIG_HOME="$work/config" XDG_RUNTIME_DIR="$work/runtime"
export SLINT_BACKEND=winit-software
mkdir -m 700 "$HOME" "$XDG_CONFIG_HOME" "$XDG_RUNTIME_DIR"
command -v python >/dev/null && { echo 'Unexpected Python in the tested runtime'; exit 1; }
command -v python3 >/dev/null && { echo 'Unexpected Python3 in the tested runtime'; exit 1; }
if command -v pacman >/dev/null || [[ -x /usr/bin/pacman ]]; then
  echo 'Pacman is unexpectedly available at runtime.' >&2
  exit 1
fi
cp /opt/arch-packages.txt "$evidence/arch-packages.txt"
ldd "$desktop" > "$evidence/arch-linked.txt"
if grep -F 'not found' "$evidence/arch-linked.txt"; then exit 1; fi
"$desktop" --version | tee "$evidence/arch-version.txt"
"$desktop" --inspect system --en > "$evidence/arch-system.txt"
grep -F 'Operating system: Arch Linux' "$evidence/arch-system.txt"
"$desktop" --check-startup-cache | grep -Fx 'Startup cache check is disabled.'
[[ ! -e "$XDG_CONFIG_HOME/steamos-toolbox" ]]

# Check the genuine, generated CA bundle in this clean Arch image. OpenSSL
# independently computes the first certificate fingerprint. Never install or
# refresh trust to exercise the Toolbox check.
bundle=/etc/ca-certificates/extracted/tls-ca-bundle.pem
[[ -f "$bundle" && ! -L "$bundle" ]]
before=$(sha256sum "$bundle")
digest=$(openssl x509 -in "$bundle" -outform DER | sha256sum | cut -d ' ' -f1)
"$desktop" --check-watt-legacy-trust "$digest" | tee "$evidence/arch-ca-positive.txt"
grep -E 'bundle: [1-9][0-9]* matching certificate' "$evidence/arch-ca-positive.txt"
"$desktop" --check-watt-legacy-trust "$(printf '%064d' 0)" | tee "$evidence/arch-ca-negative.txt"
grep -F 'bundle: 0 matching certificate' "$evidence/arch-ca-negative.txt"
[[ $(sha256sum "$bundle") == "$before" ]]
echo 'Native Arch TLS bundle matched an independent OpenSSL fingerprint; bundle bytes were unchanged.'

xvfb-run --auto-servernum --server-args="-screen 0 1280x800x24" bash -ceu '
    "$1" > "$2/arch-x11.log" 2>&1 &
    pid=$!
    trap "kill $pid 2>/dev/null || true" EXIT
    ids=$(timeout 20s xdotool search --sync --onlyvisible --name "^SteamOS Toolbox$") || {
      cat "$2/arch-x11.log" >&2; exit 1;
    }
    kill -0 "$pid"
    xwd -silent -id "$(sed -n "1p" <<< "$ids")" -out "$2/arch-x11.xwd"
    test -s "$2/arch-x11.xwd"
' bash "$desktop" "$evidence"
[[ $(sha256sum "$bundle") == "$before" ]]
echo 'Packaged CLI and X11 desktop started offline as an ordinary user in clean Arch Linux without Python or pacman.'
