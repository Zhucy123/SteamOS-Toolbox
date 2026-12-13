#!/usr/bin/env bash
# Native Ubuntu ARM64 compatibility smoke, not SteamOS hardware. No system writes.
set -euo pipefail
export LANG=C.UTF-8
test "$(uname -m)" = aarch64
test "$(id -u)" != 0
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export HOME="$work/home" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data"
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"
export SLINT_BACKEND=winit-software
export WINIT_UNIX_BACKEND=x11
build="$PWD/target/release"
version=$("$build/steamos-toolbox" --version)
version=${version#SteamOS Toolbox }
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-beta\.[0-9]+$ ]]
pkg=steamos-toolbox-"$version"-linux-aarch64-preview
stage="$work/package/$pkg"
mkdir -p dist "$stage"
install -m 755 "$build/steamos-toolbox" "$stage/"
cp LICENSE COMPATIBILITY.md FEATURES.md PARITY.md TEST-PLAN.md "$stage/"
bash ci/package-readme.sh >"$stage/README.md"
cp -r licenses "$stage/"
tar --format=ustar -C "$work/package" -czf "dist/$pkg.tar.gz" "$pkg"
(cd dist; sha256sum "$pkg.tar.gz" > "$pkg.tar.gz.sha256"; sha256sum -c "$pkg.tar.gz.sha256")
tar -xzf "dist/$pkg.tar.gz" -C "$work"
app="$work/$pkg/steamos-toolbox"
readelf -h "$app" | grep -F AArch64
"$app" --inspect system --en | tee dist/arm64-runtime.txt | grep -Fx 'Build architecture: aarch64'
"$app" --inspect flatpak --en >/dev/null
"$app" --action install org.mozilla.firefox | grep -F 'No changes made.'
for op in 'ge-install latest' decky-service-install krdc-install 'clover-esp-backup /esp'; do
  read -r -a args <<< "$op"
  if "$app" --action "${args[@]}" >"$work/refused" 2>&1; then exit 1; fi
  grep -F 'not available on this build architecture' "$work/refused"
done
if "$app" --install-release-feed /unused --public-key invalid --to "$work/unused" --apply >"$work/refused" 2>&1; then exit 1; fi
grep -F 'not available on this build architecture' "$work/refused"
test ! -e "$work/unused"
if "$app" --check-startup-https >"$work/refused" 2>&1; then exit 1; fi
grep -F 'not available on this build architecture' "$work/refused"
if "$build/steamos-toolbox-admin" zram bootstrap conservative >"$work/refused" 2>&1; then exit 1; fi
grep -F 'Administrator operations are not available' "$work/refused"
export app
xvfb-run -a -s '-screen 0 1280x800x24' bash -ceu '
 unset WAYLAND_DISPLAY
 "$app" >"$HOME/gui.log" 2>&1 &
 pid=$!
 trap "kill $pid 2>/dev/null || true" EXIT
 timeout 20s xdotool search --sync --onlyvisible --name "^SteamOS Toolbox$" >/dev/null
 kill -0 "$pid"
'
printf '%s\n' 'ARM64 archive verified, native CLI restrictions and X11 desktop startup passed.' | tee -a dist/arm64-runtime.txt
