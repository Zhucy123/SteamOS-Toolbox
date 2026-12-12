#!/usr/bin/env bash
# Audit the two shipped x86_64 executables, without executing either.
set -euo pipefail
export LC_ALL=C
if [[ $# != 1 ]]; then
    echo 'Usage: bash ci/check-glibc.sh DIRECTORY_CONTAINING_RELEASE_BINARIES' >&2
    exit 2
fi
for executable in steamos-toolbox steamos-toolbox-admin; do
    file=$1/$executable
    [[ -f $file && ! -L $file ]]
    elf=$(readelf -W -h "$file")
    [[ $elf == *'Advanced Micro Devices X86-64'* && $elf == *'ELF64'* ]]
    dynamic=$(readelf -W -d "$file")
    if [[ $dynamic == *'(RPATH)'* || $dynamic == *'(RUNPATH)'* ]]; then
        echo "$executable has an unexpected embedded library search path" >&2
        exit 1
    fi
    versions=$(readelf -W -V "$file")
    if grep -q 'GLIBC_PRIVATE' <<<"$versions"; then
        echo "$executable requires private glibc symbols" >&2
        exit 1
    fi
    highest=$(grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' <<<"$versions" | sort -Vu | tail -n1)
    [[ -n $highest ]]
    if [[ $(printf '%s\n' 2.35 "${highest#GLIBC_}" | sort -V | tail -n1) != 2.35 ]]; then
        echo "$executable needs $highest; this release allows at most GLIBC_2.35" >&2
        exit 1
    fi
    printf '%s: %s (ceiling GLIBC_2.35)\n' "$executable" "$highest"
done
