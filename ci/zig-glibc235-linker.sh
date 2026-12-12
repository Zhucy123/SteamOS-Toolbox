#!/usr/bin/env bash
# Build-time linker and C compiler; SteamOS users do not need Zig.
set -euo pipefail
args=()
while (( $# )); do
    case $1 in
        --target=x86_64-unknown-linux-gnu|-target=x86_64-unknown-linux-gnu) shift ;;
        --target|-target)
            [[ ${2:-} == x86_64-unknown-linux-gnu ]] || { echo "Unexpected C target: ${2:-missing}" >&2; exit 2; }
            shift 2 ;;
        --target=*|-target=*) echo "Unexpected C target: $1" >&2; exit 2 ;;
        *) args+=("$1"); shift ;;
    esac
done
# cc-rs passes the Rust triple because Zig identifies as Clang. Use Zig's
# equivalent, including the glibc version, for C as well as final linking.
exec "${TOOLBOX_ZIG:-zig}" cc -target x86_64-linux-gnu.2.35 "${args[@]}"
