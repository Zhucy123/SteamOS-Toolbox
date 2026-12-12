#!/usr/bin/env bash
# Run against the actual Ubuntu Base loader and its libraries, with a disposable HOME.
set -euo pipefail
if [[ $# != 2 && ( $# != 3 || $3 != --gui-libs ) ]]; then
    echo 'Usage: bash ci/jammy-cli-smoke.sh UBUNTU_BASE_DIRECTORY RELEASE_BIN_DIRECTORY [--gui-libs]' >&2
    exit 2
fi
export LC_ALL=C
root=$(realpath -e -- "$1")
bin=$(realpath -e -- "$2")
[[ $root != / ]]
lib=$(realpath -e -- "$root/usr/lib/x86_64-linux-gnu")
[[ $lib == "$root/"* ]]
extra=$(realpath -e -- "$root/lib/x86_64-linux-gnu")
[[ $extra == "$root/"* ]]
ld="$lib/ld-linux-x86-64.so.2"
# Refuse a host or other glibc copy masquerading as the baseline.
ident=$("$ld" --version)
[[ $ident == *'Ubuntu GLIBC 2.35'* ]]
bash "$(dirname "$0")/check-glibc.sh" "$bin"
home=$(mktemp -d)
trap 'rm -rf -- "$home"' EXIT
mkdir -m 700 "$home/config" "$home/data" "$home/cache"
safe=(env -i "HOME=$home" "XDG_CONFIG_HOME=$home/config" "XDG_DATA_HOME=$home/data"     "XDG_CACHE_HOME=$home/cache" PATH=/nonexistent LANG=C)
flags=(--inhibit-cache --library-path "$lib:$extra")

check_loaded() {
    local file=$1 so path libs
    libs=$("${safe[@]}" "$ld" "${flags[@]}" --list "$file")
    # Only the kernel-provided vDSO and this rootfs's loader may lack a normal SONAME mapping.
    while IFS= read -r so; do
        case "$so" in
            *linux-vdso.so.*) ;;
            *'statically linked')
                # Jammy's small X11-XCB bridge has no DT_NEEDED entries.
                # It is opened at startup and must not come from the host.
                [[ "$file" == "$lib"/libX11-xcb.so.1* ]]
                [[ $(readelf -d "$file") == *'Library soname: [libX11-xcb.so.1]'* ]]
                [[ $(readelf -d "$file") != *'(NEEDED)'* ]] ;;
            *' => '*)
                path=${so#* => }; path=${path%% *}
                path=$(realpath -e -- "$path")
                [[ $path == "$lib/"* || $path == "$extra/"* ]] ;;
            *ld-linux-x86-64.so.2*)
                path=${so#"${so%%[![:space:]]*}"}; path=${path%% *}
                [[ $(realpath -e -- "$path") == "$ld" ]] ;;
            *) echo "Unverified runtime dependency for $file: $so" >&2; exit 1 ;;
        esac
    done <<<"$libs"
}
for exe in steamos-toolbox steamos-toolbox-admin; do
    check_loaded "$bin/$exe"
done
if [[ ${3:-} == --gui-libs ]]; then
    for soname in libfontconfig.so.1 libX11.so.6 libX11-xcb.so.1 libXcursor.so.1 libXi.so.6 libXrandr.so.2 \
                  libxcb.so.1 libxkbcommon.so.0 libxkbcommon-x11.so.0 \
                  libwayland-client.so.0 libwayland-cursor.so.0; do
        libfile=$(realpath -e -- "$lib/$soname")
        [[ $libfile == "$lib/"* ]]
        check_loaded "$libfile"
    done
    echo 'X11, Wayland and font library dependencies resolve inside the Ubuntu 22.04 runtime.'
fi
"${safe[@]}" "$ld" "${flags[@]}" "$bin/steamos-toolbox" --version
"${safe[@]}" "$ld" "${flags[@]}" "$bin/steamos-toolbox" --inspect system --en
help=$("${safe[@]}" "$ld" "${flags[@]}" "$bin/steamos-toolbox-admin" --help)
grep -q 'steamos-toolbox-admin' <<<"$help"
echo 'Both release executables ran with the Ubuntu 22.04 loader and only its linked libraries.'
