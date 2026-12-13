#!/bin/bash
# Run as an unprivileged user inside a clean runtime container, without the build tree.
set -euo pipefail

if [[ $(id -u) == 0 ]]; then
  echo "Run the runtime smoke test as an ordinary user." >&2
  exit 2
fi
for tool in pacman apt apt-get dpkg; do
  if command -v "$tool" >/dev/null || [[ -x "/usr/bin/$tool" ]]; then
    echo "Package manager $tool is unexpectedly available." >&2
    exit 1
  fi
done
echo 'Exact archive under test: package management unavailable.'
input=${1:-/artifact}
output=${2:-/output}
mode=${3:-all}
[[ -d "$input" && -d "$output" && ( "$mode" == all || "$mode" == verify-only ) ]]
src=$(cd "$input" && pwd -P)
output=$(cd "$output" && pwd -P)
work=$(mktemp -d)
app=""
weston_pid=""
cleanup() {
  [[ -z "$app" ]] || kill "$app" 2>/dev/null || true
  [[ -z "$weston_pid" ]] || kill "$weston_pid" 2>/dev/null || true
  rm -rf -- "$work"
}
trap cleanup EXIT

shopt -s nullglob
archives=("$src"/steamos-toolbox-*-linux-x86_64.tar.gz)
[[ ${#archives[@]} == 1 ]] || { echo "Expected exactly one SteamOS Toolbox archive." >&2; exit 2; }
archive=${archives[0]}
filename=${archive##*/}
checksum="$archive.sha256"
[[ -f "$checksum" ]] || { echo "Missing release SHA-256 file." >&2; exit 2; }
mapfile -t hashes < "$checksum"
[[ ${#hashes[@]} == 1 ]] || { echo "Expected a single package checksum." >&2; exit 2; }
read -r digest expected extra <<< "${hashes[0]}"
[[ "$digest" =~ ^[a-fA-F0-9]{64}$ && "$expected" == "$filename" && -z "${extra:-}" ]] || {
  echo "Checksum does not name this package." >&2; exit 2;
}
(cd "$src" && printf '%s  %s\n' "$digest" "$filename" | sha256sum --strict -c -)
mkdir "$work/unpacked"
# This archive is the trusted output from the preceding CI job, not a downloaded input from a user.
tar --no-same-owner --no-same-permissions -xzf "$archive" -C "$work/unpacked"
cd "$work/unpacked/${filename%.tar.gz}"
[[ -f ./steamos-toolbox && -x ./steamos-toolbox && ! -L ./steamos-toolbox ]]
for alias in steamdeck-toolbox clover-settings; do
  [[ -L "./$alias" && $(readlink "./$alias") == steamos-toolbox ]]
done
export HOME="$work/home" XDG_RUNTIME_DIR="$work/run"
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share"
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR"
export SLINT_BACKEND=winit-software
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET LD_PRELOAD LD_LIBRARY_PATH

./steamos-toolbox --check-startup-cache | grep -Fx 'Startup cache check is disabled.'
[[ ! -e "$XDG_CONFIG_HOME/steamos-toolbox" ]]
./steamos-toolbox --version | tee "$output/version.txt"
./clover-settings --inspect clover --en > "$output/clover-cli.txt"
grep -q 'Clover boot settings' "$output/clover-cli.txt"
./steamos-toolbox --inspect decky-services --en > "$output/decky-status.txt"
./steamos-toolbox --inspect decky-retirement --en > "$output/decky-retirement.txt"
grep -Fxq 'Legacy Decky system unit state is unknown.' "$output/decky-retirement.txt"
grep -Fq 'No service was changed' "$output/decky-retirement.txt"
grep -Fxq 'System plugin_loader.service: unavailable' "$output/decky-status.txt"
grep -Fxq 'User plugin_loader.service: unavailable' "$output/decky-status.txt"
grep -Fxq 'User steamos-toolbox-decky.service: unavailable' "$output/decky-status.txt"
grep -Fxq 'Some states are unavailable; coexistence cannot be ruled out.' "$output/decky-status.txt"
[[ "$mode" != verify-only ]] || exit 0

ldd ./steamos-toolbox > "$output/linked-libraries.txt"
if grep -q 'not found' "$output/linked-libraries.txt"; then
  cat "$output/linked-libraries.txt" >&2
  exit 1
fi
fc-match -f '%{family}\n' ':lang=zh-cn' | tee "$output/font-zh.txt"
grep -qi 'Noto Sans CJK' "$output/font-zh.txt"
mkdir -p "$XDG_CONFIG_HOME/steamos-toolbox"

# Capture Chinese and English from real mapped X11 windows. Save the XWD images for visual review.
xvfb-run --auto-servernum --server-args="-screen 0 1280x800x24"   bash -ceu '
    apk=""
    stop_app() { [[ -z "$apk" ]] || kill "$apk" 2>/dev/null || true; }
    trap stop_app EXIT
    launch() {
      printf "language=%s\nappearance=dark\n" "$3" > "$XDG_CONFIG_HOME/steamos-toolbox/preferences"
      "./$1" >"$4/$1-x11-$3.log" 2>&1 &
      apk=$!
      ids=$(timeout 15s xdotool search --sync --onlyvisible --name "$2") || {
        cat "$4/$1-x11-$3.log" >&2; return 1;
      }
      kill -0 "$apk"
      sleep 0.35
      first=$(printf "%s\n" "$ids" | head -n 1)
      xwd -silent -id "$first" -out "$4/$1-x11-$3.xwd"
      test -s "$4/$1-x11-$3.xwd"
      kill "$apk"
      wait "$apk" 2>/dev/null || true
      apk=""
    }
    launch steamos-toolbox "^SteamOS Toolbox$" zh "$1"
    launch steamos-toolbox "^SteamOS Toolbox$" en "$1"
    launch clover-settings "^SteamOS Toolbox - Clover Settings$" zh "$1"
  ' bash "$output"

# Exercise the desktop parser rather than running the binary directly. The
# program and the XDG Desktop both deliberately contain spaces and Chinese.
mkdir "$HOME/工具箱 Files" "$HOME/我的 桌面"
printf 'XDG_DESKTOP_DIR="%s/我的 桌面"\n' '$HOME' > "$XDG_CONFIG_HOME/user-dirs.dirs"
shortcut_binary="$HOME/工具箱 Files/steamos-toolbox"
cp ./steamos-toolbox "$shortcut_binary"
shortcut="$HOME/我的 桌面/org.steamos_toolbox.CloverSettings.desktop"
"$shortcut_binary" --action clover-settings-shortcut
[[ ! -e "$shortcut" ]]
if "$shortcut_binary" --action clover-settings-shortcut --system --apply ||
   "$shortcut_binary" --action clover-settings-shortcut '/tmp/not-an-allowed-target' --apply; then
  echo "Shortcut accepted an invalid target or system scope" >&2; exit 1
fi
[[ ! -e "$shortcut" ]]
"$shortcut_binary" --action clover-settings-shortcut --apply
[[ -f "$shortcut" && ! -L "$shortcut" && $(stat -c %a "$shortcut") == 700 ]]
grep -Fx 'Exec="'"$shortcut_binary"'" --clover-settings' "$shortcut"
before=$(sha256sum "$shortcut")
if "$shortcut_binary" --action clover-settings-shortcut --apply; then
  echo "Existing shortcut was accepted as a new file" >&2; exit 1
fi
[[ $(sha256sum "$shortcut") == "$before" ]]
app_shortcut="$HOME/我的 桌面/org.steamos_toolbox.Toolbox.desktop"
"$shortcut_binary" --action toolbox-desktop-shortcut
[[ ! -e "$app_shortcut" ]]
"$shortcut_binary" --action toolbox-desktop-shortcut --apply
[[ -f "$app_shortcut" && ! -L "$app_shortcut" && $(stat -c %a "$app_shortcut") == 700 ]]
grep -Fx 'Exec="'"$shortcut_binary"'"' "$app_shortcut"

for file in "$shortcut" "$app_shortcut"; do
  grep -Fx "Icon=org.steamos_toolbox.Toolbox" "$file"
  grep -Fx "StartupWMClass=$(basename "$file" .desktop)" "$file"
done
"$shortcut_binary" --register-desktop-icons --apply
test -s "$XDG_DATA_HOME/icons/hicolor/scalable/apps/org.steamos_toolbox.Toolbox.svg"
for id in org.steamos_toolbox.Toolbox org.steamos_toolbox.CloverSettings; do
  grep -Fx "NoDisplay=true" "$XDG_DATA_HOME/applications/$id.desktop"
done
app_before=$(sha256sum "$app_shortcut")

# Legacy install_gui.sh used ~/Desktop independently of the XDG Desktop.
mkdir "$HOME/Desktop"
old="$HOME/Desktop/Deck工具箱.desktop"
saved="$HOME/Desktop/.steamos-toolbox-legacy-Deck工具箱.desktop.bak"
cat > "$old" <<LEGACY
[Desktop Entry]
Type=Application
Name=Deck工具箱
Exec=/usr/bin/python3 "$HOME/steamdeck_gui.py"
Icon=input-gamepad-symbolic
Terminal=false
StartupNotify=true
Categories=Utility;
LEGACY
printf 'legacy target sentinel; not executable\n' > "$HOME/steamdeck_gui.py"
chmod 700 "$old"
cp "$old" "$work/old-reference"
"$shortcut_binary" --legacy-desktop park | grep -F 'No changes made.'
cmp "$work/old-reference" "$old"
[[ ! -e "$saved" ]]
"$shortcut_binary" --legacy-desktop park --apply
[[ ! -e "$old" && $(stat -c %a "$saved") == 700 ]]
cmp "$work/old-reference" "$saved"
printf 'an unrelated shortcut\n' > "$old"
if "$shortcut_binary" --legacy-desktop restore --apply; then
  echo 'Legacy restore overwrote a conflicting shortcut' >&2; exit 1
fi
grep -Fx 'an unrelated shortcut' "$old"
rm -- "$old"
"$shortcut_binary" --legacy-desktop restore --apply
[[ ! -e "$saved" && $(stat -c %a "$old") == 700 ]]
cmp "$work/old-reference" "$old"
grep -Fx 'legacy target sentinel; not executable' "$HOME/steamdeck_gui.py"
[[ $(sha256sum "$app_shortcut") == "$app_before" ]]
echo 'Legacy Desktop entry archived and restored byte-for-byte; its Python target and the new shortcut were not changed.'

xvfb-run --auto-servernum --server-args="-screen 0 1280x800x24" bash -ceu '
    gio launch "$1"
    id=$(timeout 15s xdotool search --sync --onlyvisible --name "^SteamOS Toolbox - Clover Settings$")
    xwd -silent -id "$(sed -n "1p" <<< "$id")" -out "$2/clover-shortcut-x11.xwd"
    test -s "$2/clover-shortcut-x11.xwd"
    gio launch "$3"
    id=$(timeout 15s xdotool search --sync --onlyvisible --name "^SteamOS Toolbox$")
    xwd -silent -id "$(sed -n "1p" <<< "$id")" -out "$2/toolbox-shortcut-x11.xwd"
    test -s "$2/toolbox-shortcut-x11.xwd"
' bash "$shortcut" "$output" "$app_shortcut"
echo 'An actual desktop entry launched Clover Settings from a path with spaces and Chinese; existing shortcut bytes were preserved.'
echo 'The new Toolbox desktop entry launched the main application directly from a Unicode path.'
bash /opt/managed-desktop-smoke.sh "$shortcut_binary" "$archive" "$HOME/我的 桌面" "$output"

# Before font bundling this crop contained only the separator dot (about 32 lit pixels).
# Check the subtitle, not the English title or any chrome, to catch missing CJK glyphs.
convert "$output/steamos-toolbox-x11-zh.xwd" -crop 282x24+24+49 +repage \
  -colorspace gray -threshold 35% -format '%[fx:mean*w*h]\n' info: > "$output/zh-subtitle-ink.txt"
awk 'NR==1 && $1 >= 105 { ok=1 } END { exit !ok }' "$output/zh-subtitle-ink.txt" || {
  echo "Chinese subtitle did not render enough glyph pixels." >&2
  exit 1
}
for screenshot in "$output"/*.xwd; do
  convert "$screenshot" "${screenshot%.xwd}.png"
  rm -- "$screenshot"
done

# Change appearance through the real desktop picker, compare rendered window pixels,
# then relaunch and switch language without losing the selected theme.
xvfb-run --auto-servernum --server-args="-screen 0 1280x800x24" bash -ceu '
    app=""
    capture="$1/theme-pixel.xwd"
    settings="$XDG_CONFIG_HOME/steamos-toolbox/preferences"
    stop() {
      if [[ -n "$app" ]]; then
        kill "$app" 2>/dev/null || true
        wait "$app" 2>/dev/null || true
        app=""
      fi
    }
    trap stop EXIT
    start() {
      ./steamos-toolbox >> "$1/theme-x11.log" 2>&1 &
      app=$!
      window=$(timeout 15s xdotool search --sync --onlyvisible --name "^SteamOS Toolbox$" | head -n 1)
      width=$(xdotool getwindowgeometry --shell "$window" | sed -n "s/^WIDTH=//p")
      [[ "$width" -ge 630 ]]
      xdotool windowfocus --sync "$window"
    }
    saved() {
      for _ in {1..40}; do
        grep -Fxq "appearance=$1" "$settings" && return
        kill -0 "$app"
        sleep 0.1
      done
      cat "$settings" >&2
      echo "Theme $1 was not saved." >&2
      return 1
    }
    saved_language() {
      for _ in {1..40}; do
        grep -Fxq "language=$1" "$settings" && return
        kill -0 "$app"
        sleep 0.1
      done
      xwd -silent -id "$window" -out "$capture"
      cat "$settings" >&2
      echo "Language $1 was not saved." >&2
      return 1
    }
    pixel() {
      for _ in {1..40}; do
        xwd -silent -id "$window" -out "$capture"
        actual=$(convert "$capture" -crop 1x1+6+6 +repage -depth 8 -format "%[hex:p{0,0}]" info:)
        [[ "${actual,,}" == "$1" ]] && return
        kill -0 "$app"
        sleep 0.1
      done
      echo "Expected theme color $1; measured $actual." >&2
      return 1
    }
    printf "language=zh\nappearance=dark\n" > "$settings"
    start "$1"
    pixel 101720
    xdotool mousemove --window "$window" "$((width - 398))" 38 click 1
    sleep 0.2
    xdotool key --clearmodifiers Down Return
    saved light
    pixel eef3f7
    stop
    start "$1"
    saved light
    pixel eef3f7
    xdotool mousemove --window "$window" "$((width - 246))" 38 click 1
    sleep 0.2
    xdotool key --clearmodifiers Down Return
    saved_language en
    saved light
    pixel eef3f7
    # After switching languages the picker must still be positioned on light.
    xdotool mousemove --window "$window" "$((width - 398))" 38 click 1
    sleep 0.2
    xdotool key --clearmodifiers Up Return
    saved dark
    pixel 101720
    xdotool mousemove --window "$window" "$((width - 246))" 38 click 1
    sleep 0.2
    xdotool key --clearmodifiers Down Return
    saved_language system
    saved dark
    pixel 101720
    stop
    rm -- "$capture"
    echo "X11 desktop saved theme and System language without resetting either setting."
  ' bash "$output"

# Prefer the native Wayland backend, with no DISPLAY from which to fall back to X11.
printf 'language=zh\nappearance=dark\n' > "$XDG_CONFIG_HOME/steamos-toolbox/preferences"
# Isolate the legacy Weston compositor per test so teardown from one client
# cannot reset the connection while the next client is trying to map.
for program in steamos-toolbox clover-settings; do
  export WAYLAND_DISPLAY="toolbox-$program"
  compositor="$output/weston-$program.log"
  weston --no-config --shell=kiosk-shell.so --backend=headless-backend.so --use-pixman --socket="$WAYLAND_DISPLAY" \
    --width=1280 --height=800 --idle-time=0 --log="$compositor" &
  weston_pid=$!
  for _ in {1..80}; do
    [[ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] || break
    kill -0 "$weston_pid" || { cat "$compositor" >&2; exit 1; }
    sleep 0.1
  done
  [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]]
  log="$output/$program-wayland.log"
  WAYLAND_DEBUG=client "./$program" >"$log" 2>&1 &
  app=$!
  for _ in {1..100}; do
    if grep -q 'ack_configure' "$log" && grep -Eq 'wl_surface.*commit\(' "$log"; then break; fi
    kill -0 "$weston_pid" && kill -0 "$app" || { cat "$compositor" "$log" >&2; exit 1; }
    sleep 0.15
  done
  grep -q 'ack_configure' "$log"
  grep -Eq 'wl_surface.*commit\(' "$log"
  kill -0 "$app" || { cat "$compositor" "$log" >&2; exit 1; }
  kill -0 "$weston_pid" || { cat "$compositor" "$log" >&2; exit 1; }
  kill "$app"
  wait "$app" 2>/dev/null || true
  app=""
  kill "$weston_pid" 2>/dev/null || true
  wait "$weston_pid" 2>/dev/null || true
  weston_pid=""
done

printf 'verified archive, unprivileged X11 and native Wayland startup; Chinese X11 captures require visual review\n' > "$output/result.txt"
