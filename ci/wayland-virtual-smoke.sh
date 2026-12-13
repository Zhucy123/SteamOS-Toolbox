#!/usr/bin/env bash
# Invoke through dbus-run-session in an isolated test environment.
set -euo pipefail
[[ $(id -u) != 0 && $# == 1 && -n ${DBUS_SESSION_BUS_ADDRESS:-} ]]
app=$(realpath -e "$1")
work=$(mktemp -d)
export HOME="$work" XDG_RUNTIME_DIR="$work/run" KWIN_COMPOSE=Q
unset DISPLAY WAYLAND_DISPLAY XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME
mkdir -m 700 "$XDG_RUNTIME_DIR"
kwin_wayland --virtual --width 1280 --height 800 --no-lockscreen --no-global-shortcuts --socket toolbox &
kw=$!
trap 'kill "$kw" 2>/dev/null || true; wait "$kw" || true; rm -rf -- "$work"' EXIT
for _ in {1..100}; do
    [[ -S "$XDG_RUNTIME_DIR/toolbox" ]] && break
    kill -0 "$kw"
    sleep .1
done
[[ -S "$XDG_RUNTIME_DIR/toolbox" ]]
check_window() (
    log="$work/$1.log"
    WAYLAND_DISPLAY=toolbox WAYLAND_DEBUG=client SLINT_BACKEND=winit-software WINIT_UNIX_BACKEND=wayland \
        "$app/$1" 2>"$log" &
    pid=$!
    trap 'kill "$pid" 2>/dev/null || true; wait "$pid" || true' EXIT
    for _ in {1..100}; do
        kill -0 "$pid"
        if awk -v title="$2" -v app_id="$3" '
            index($0, ".set_app_id(\"" app_id "\")") { identified=1 }
            index($0, ".set_title(\"" title "\")") { titled=1 }
            titled && /wl_surface[#@][0-9]+\.attach\(wl_buffer/ { attached=1 }
            attached && /wl_surface[#@][0-9]+\.commit\(/ { committed=1 }
            committed && /wl_callback[#@][0-9]+\.done\(/ { rendered=1 }
            END { exit !(rendered && identified) }
        ' "$log"; then
            echo "Wayland buffer submitted and callback received: $2 ($3)"
            return 0
        fi
        sleep .1
    done
    echo "Missing Wayland frame or expected application ID for $1" >&2
    return 1
)
check_window steamos-toolbox "SteamOS Toolbox" org.steamos_toolbox.Toolbox
check_window clover-settings "SteamOS Toolbox - Clover Settings" org.steamos_toolbox.CloverSettings
