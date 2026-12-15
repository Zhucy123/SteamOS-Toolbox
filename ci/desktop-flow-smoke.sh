#!/usr/bin/env bash
# Run through dbus-run-session in an isolated PID namespace (see TEST-PLAN).
# Click only on a private 1280x800 X server, using mock Flatpak and a test library.
set -euo pipefail
[[ ( $# == 1 || ( $# == 2 && $2 == --latency ) ) && $(id -u) != 0 && -n ${DBUS_SESSION_BUS_ADDRESS:-} ]]
binary=$(realpath -e -- "$1/steamos-toolbox")
[[ -x $binary ]]
umask 077
unset SLINT_SCALE_FACTOR FLATPAK_USER_DIR FLATPAK_SYSTEM_DIR STEAM_DIR
export LANG=C LC_ALL=C
work=$(mktemp -d)
export HOME="$work" XDG_RUNTIME_DIR="$work/run" KWIN_COMPOSE=Q
unset DISPLAY WAYLAND_DISPLAY XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME XAUTHORITY
mkdir -m700 "$XDG_RUNTIME_DIR"
kwin_wayland --virtual --width 1280 --height 800 --no-lockscreen --no-global-shortcuts --socket toolbox >"$work/virtual.log" 2>&1 &
kw=$!
trap 'kill ${app:-} ${xpid:-} "$kw" 2>/dev/null || true; wait || true; rm -rf -- "$work"' EXIT
for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/toolbox" ]] && break; sleep .1; done
WAYLAND_DISPLAY=toolbox Xwayland -geometry 1280x800 -noreset -nolisten tcp -displayfd 3 3>"$work/display" >>"$work/virtual.log" 2>&1 &
xpid=$!
for _ in {1..100}; do [[ -s "$work/display" ]] && break; sleep .1; done
[[ -s "$work/display" ]]
export DISPLAY=:$(cat "$work/display")
export SLINT_BACKEND=winit-software WINIT_UNIX_BACKEND=x11 WINIT_X11_SCALE_FACTOR=1
lib="$HOME/.local/share/Steam/steamapps"
mkdir -p "$lib/shadercache/23" "$lib/compatdata/23" "$lib/.steamos-toolbox-shader-backups/56" "$HOME/bin"
echo '"AppState" { "appid" "23" "name" "Example Game" }' > "$lib/appmanifest_23.acf"
cat >"$HOME/bin/flatpak" <<'MOCK'
#!/bin/bash
echo "$*" >>"$HOME/log"
case "$1:$2" in
--system:list)
    if [[ -f $HOME/hold-list ]]; then
        touch "$HOME/reading"
        while [[ -f $HOME/hold-list ]]; do sleep .05; done
        touch "$HOME/released"
    fi
    printf 'com.qq.QQ\tLinux QQ\t3.2\tsystem\n';;
--user:list)
    if [[ -f $HOME/wps ]]; then touch "$HOME/updated-list"; printf 'com.wps.Office\tWPS Office\t1.0\tuser\n'; fi
    if [[ -f $HOME/wechat ]]; then printf 'com.tencent.WeChat\tWeChat\t%s\tuser\n' "$(cat "$HOME/wechat")"; fi;;
--user:remote-ls) printf 'com.tencent.WeChat\tstable\ncom.wps.Office\tstable\n';;
--user:install)
    if [[ -f $HOME/slow ]]; then touch "$HOME/started"; sleep 20; fi
    if [[ -f $HOME/full ]]; then echo "No space left on device /private/example" >&2; exit 1; fi
    [[ $* == '--user install --noninteractive flathub app/com.tencent.WeChat//stable app/com.wps.Office//stable' ]] || exit 1
    touch "$HOME/wps"
    echo 1.0 >"$HOME/wechat";;
--user:run) [[ $* == '--user run com.tencent.WeChat' ]] || exit 1; touch "$HOME/launched";;
--user:update) [[ -f $HOME/wechat ]] || exit 1; echo 2.0 >"$HOME/wechat";;
--user:uninstall) [[ $* == '--user uninstall --noninteractive --app com.tencent.WeChat com.wps.Office' ]] || exit 1; rm "$HOME/wechat" "$HOME/wps";;
*) exit 1;;
esac
MOCK
chmod +x "$HOME/bin/flatpak"
PATH="$HOME/bin:$PATH" "$binary" >"$work/window.log" 2>&1 &
app=$!
id=$(timeout 15 xdotool search --sync --onlyvisible --all --pid "$app" --name '^SteamOS Toolbox$' )
xdotool windowmove "$id" 0 0
xdotool windowfocus --sync "$id"
click() {
    [[ $(xdotool getwindowpid "$id") == "$app" ]]
    xdotool mousemove --window "$id" "$1" "$2" click 1
}
wait_for() {
    for _ in {1..80}; do
        if "$@" >/dev/null 2>&1; then return; fi
        sleep .1
    done
    cat "$work/window.log" "$HOME/log" >&2
    return 1
}
sleep 1
[[ $(xdotool getwindowgeometry --shell "$id" | awk -F= '/^(WIDTH|HEIGHT)=/{print $2}' | xargs) == "1096 664" ]]
if [[ ${2:-} == --latency ]]; then
    [[ $(xdotool getwindowpid "$id") == "$app" ]]
    python3 "$(dirname "$0")/desktop-latency.py" "$id" "$work/display"
    exit
fi
# Use the Home shortcut to keep the multi-tab software view for this flow.
# Category-to-form navigation is covered separately by the directory tests.
click 285 445
wait_for grep -q -- '--system list' "$HOME/log"
sleep .5
click 1028 201
sleep .5
test ! -e "$HOME/wechat"
click 738 500
sleep .5
test ! -e "$HOME/wechat"
history_file="$HOME/.local/state/steamos-toolbox/activity.json"
test ! -e "$history_file"
# Cancel a running transaction. Its outcome must survive a second failed attempt.
touch "$HOME/slow"
click 1028 201
sleep .5
click 346 506
wait_for test -f "$HOME/started"
sleep .5
# Closing is disabled while the mock transaction is active.
click 1054 38
kill -0 "$app"
click 540 426
wait_for grep -q '"cancel_requested":true' "$history_file"
test ! -e "$HOME/wechat"
rm "$HOME/slow"
touch "$HOME/full"
sleep .8
click 1028 201
sleep .5
click 346 506
wait_for grep -q '"issue":"space"' "$history_file"
test ! -e "$HOME/wechat"
rm "$HOME/full"
sleep .8
# Select two products in the catalog. The system QQ row is not installable.
click 1032 144
sleep .4
click 1020 206
click 1020 273
click 1020 339
sleep .4
click 1010 616
sleep .5
click 346 506
wait_for grep -Fx 1.0 "$HOME/wechat"
test -f "$HOME/wps"
wait_for test -f "$HOME/updated-list"
sleep .9
click 512 91
sleep .9
click 968 272
sleep .8
click 346 506
wait_for test -f "$HOME/launched"
sleep .9
click 968 143
sleep .5
click 346 187
sleep .5
click 346 506
wait_for grep -Fx 2.0 "$HOME/wechat"
sleep .9
# Selecting a user app locks the batch to that location, even in All locations.
click 1032 144
sleep .5
click 1024 273
click 1024 206
click 1024 345
sleep .4
click 1010 616
sleep .5
click 346 506
wait_for test ! -e "$HOME/wechat"
test ! -e "$HOME/wps"
sleep .7
# Game data: the smaller game sorts first by name, but last among nonempty caches by size.
mkdir -p "$lib/shadercache/14"
echo '"AppState" { "appid" "14" "name" "A Different Game" }' >"$lib/appmanifest_14.acf"
echo x >"$lib/shadercache/14/cache"
echo sample >"$lib/shadercache/23/cache"
click 84 108 # Home
sleep .4
click 510 445 # Backup game data
sleep 1
click 1000 138
sleep .8
click 1010 198
sleep .6
test -f "$lib/shadercache/23/cache"
click 347 506
wait_for test -f "$lib/.steamos-toolbox-shader-backups/23/cache"
grep -Fxq x "$lib/shadercache/14/cache"
sleep .7
# Search Tasks across UI languages and open the successful backup.
# Following a history link must not replay the move or change the journal.
wait_for grep -q '"op":"shader-backup"' "$history_file"
cp -- "$history_file" "$work/before-navigation.json"
click 80 460
sleep 1
click 260 96
xdotool type --delay 60 shader
click 825 96
sleep .5
click 981 183
sleep 1
cmp -- "$history_file" "$work/before-navigation.json"
test ! -e "$lib/shadercache/23/cache"
click 236 91
xdotool type --delay 60 example
sleep .4
# Check the independent permanent-deletion review, then cancel and restore.
click 936 198
sleep .6
click 1008 622
sleep .8
click 738 500
sleep .6
test -f "$lib/.steamos-toolbox-shader-backups/23/cache"
click 1014 198
sleep .6
click 347 506
wait_for grep -Fx sample "$lib/shadercache/23/cache"
wait_for grep -q shader-restore "$HOME/.local/state/steamos-toolbox/activity.json"
# Only an external tool in the temporary library. Cancel, park and restore.
tool="$HOME/.local/share/Steam/compatibilitytools.d/GE-Proton11-17"
held="$HOME/.local/share/Steam/.steamos-toolbox-parked-proton/GE-Proton11-17"
mkdir -p "$tool"
echo sample >"$tool/proton"
echo mock >"$tool/compatibilitytool.vdf"
sleep .7
click 84 108 # Home
sleep .4
click 740 445 # Install Proton
sleep 1
click 823 91
sleep .5
click 1017 180
sleep .5
click 740 506
sleep .6
test -f "$tool/proton" && test ! -e "$held" || exit 1
click 1017 180
sleep .5
click 346 506
wait_for grep -Fx sample "$held/proton"
test ! -e "$tool"
sleep .8
click 1017 180
sleep .5
click 346 506
wait_for grep -Fx sample "$tool/proton"
test ! -e "$held"
wait_for grep -q proton-external-restore "$HOME/.local/state/steamos-toolbox/activity.json"
python3 - "$HOME/.local/state/steamos-toolbox/activity.json" <<'CHECK'
import json, sys
with open(sys.argv[1]) as f:
    entries = json.load(f)
assert [entry["op"] for entry in reversed(entries)] == [
    "catalog-install", "catalog-install", "catalog-install", "flatpak-launch", "update", "uninstall", "shader-backup", "shader-restore",
    "proton-external-park", "proton-external-restore"
]
assert all(entry["success"] for entry in entries[:-2])
assert all(not entry["system"] and entry["elapsed_ms"] >= 0 for entry in entries)
assert not entries[-1]["success"] and entries[-1]["cancel_requested"]
assert not entries[-2]["success"] and entries[-2]["issue"] == "space"
assert "private/example" not in str(entries) and "com.tencent.WeChat" not in str(entries)
print("Desktop flow passed: cancellation, storage failure, eight successes, cache and Proton restored")
CHECK
# The custom close button must be reachable again after the last transaction.
click 1054 38
for _ in {1..40}; do
    if ! kill -0 "$app" 2>/dev/null; then
        wait "$app"
        app=""
        echo "Desktop flow passed: custom close guarded during task and active after completion"
        exit 0
    fi
    sleep .1
done
echo "Window did not close after completing the last task" >&2
exit 1
