#!/usr/bin/env bash
# Exercise startup and resize on private X servers only. No desktop actions.
set -euo pipefail
[[ $# == 1 && $(id -u) != 0 ]]
app=$(realpath -e -- "$1")
[[ -x "$app/steamos-toolbox" && -x "$app/clover-settings" ]]
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export HOME="$work" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data"
mkdir -m 700 "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"
unset WAYLAND_DISPLAY WAYLAND_SOCKET SLINT_SCALE_FACTOR
export LC_ALL=C SLINT_BACKEND=winit-software WINIT_UNIX_BACKEND=x11

# The 1280x800 case reproduces the 100x160 mm panel's XRandR estimate.
for spec in "1280x800 2.083333" "1920x1080 1" "2560x1440 1.5" "3840x2160 1" "3840x2160 2"; do
    read -r res scale <<< "$spec"
    export WINIT_X11_SCALE_FACTOR=$scale
    xvfb-run -a --server-args="-noreset -screen 0 ${res}x24" bash -seu -- "$app" "$res" <<'CHECK'
set -o pipefail
geometry() {
    xdotool getwindowgeometry --shell "$1" | awk -F= '/^(WIDTH|HEIGHT)=/{print $2}' | xargs
}
check_window() (
    "$1" &
    pid=$!
    trap 'kill "$pid" 2>/dev/null || true; wait "$pid" || true' EXIT
    id=$(timeout 12 xdotool search --sync --onlyvisible --name "^$2$")
    # Wait until the first native event has supplied monitor geometry.
    for _ in {1..50}; do
        read -r w h < <(geometry "$id")
        (( w > sw * 6 / 10 && w < sw && h > sh * 7 / 10 && h < sh - 64 )) && break
        sleep .1
    done
    (( w > sw * 6 / 10 && w < sw && h > sh * 7 / 10 && h < sh - 64 ))
    # Without a window manager a later resize can mask an oversized first
    # request. KWin on the Deck may already have maximized it at map time.
    xprop -id "$id" WM_CLASS | grep -F "\"$3\"" >/dev/null
    xprop -id "$id" _NET_WM_ICON | grep -F 'Icon (' >/dev/null
    # No system title bar. Bit 1 of the first field enables the decorations
    # hint, and the third field is the requested set of decorations.
    motif=$(xprop -id "$id" _MOTIF_WM_HINTS)
    motif=${motif#*= }
    IFS=", " read -r flags _ decorations _ <<<"$motif"
    (( (flags & 2) && decorations == 0 ))
    hints=$(xprop -id "$id" WM_NORMAL_HINTS)
    if [[ $sw == 1280 ]]; then
        read -r iw ih < <(awk '/specified size:/{print $(NF-2),$NF; exit}' <<<"$hints")
        (( iw < sw && ih < sh - 64 ))
    fi
    read -r mw mh < <(echo "$hints" | awk '/minimum size:/{print $(NF-2),$NF}')
    (( mw > 0 && mh > 0 && mw < w * 3 / 4 && mh < h * 3 / 4 ))
    xdotool windowsize "$id" "$((mw + 20))" "$((mh + 20))"
    sleep .35
    [[ $(geometry "$id") == "$((mw + 20)) $((mh + 20))" ]]
    kill -0 "$pid"
    echo "${sw}x${sh} at $WINIT_X11_SCALE_FACTOR, $2 opened at ${w}x${h}, minimum ${mw}x${mh}, resize retained"
)
sw=${2%x*}
sh=${2#*x}
check_window "$1/steamos-toolbox" "SteamOS Toolbox" org.steamos_toolbox.Toolbox
check_window "$1/clover-settings" "SteamOS Toolbox - Clover Settings" org.steamos_toolbox.CloverSettings
CHECK
done
