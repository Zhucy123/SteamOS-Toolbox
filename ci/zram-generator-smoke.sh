#!/usr/bin/env bash
# Run only the upstream generator's documented no-device fixture mode.
set -euo pipefail
if [[ $# != 2 ]]; then
  echo 'Usage: zram-generator-smoke.sh ADMIN_BINARY GENERATOR_BINARY' >&2
  exit 2
fi
admin=$(readlink -f "$1")
generator=$(readlink -f "$2")
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
for test in conservative:16384000:2048 balanced:16384000:4096 balanced:1048576:512; do
  IFS=: read -r profile total limit <<<"$test"
  fixture="$scratch/$profile-$total"
  system="$fixture/root/etc/systemd"
  output="$fixture/generated"
  mkdir -p "$system/zram-generator.conf.d" "$fixture/root/proc" "$output"
  printf 'MemTotal:       %s kB\n' "$total" >"$fixture/root/proc/meminfo"
  : >"$fixture/root/proc/cmdline"
  printf '[zram0]\nswap-priority = 123\n' > "$system/zram-generator.conf"
  "$admin" zram set "$profile" --print-config >"$system/zram-generator.conf.d/90-steamos-toolbox.conf"
  env SYSTEMD_LOG_LEVEL=debug RUST_LOG=debug ZRAM_GENERATOR_ROOT="$fixture/root" \
    "$generator" "$output" "$output" "$output" >"$fixture/log" 2>&1 || { cat "$fixture/log"; exit 1; }
  cat "$fixture/log"
  grep -Fx 'What=/dev/zram0' "$output/dev-zram0.swap"
  grep -Fx 'Priority=123' "$output/dev-zram0.swap"
  # Both the older Ubuntu build and the Debian build log the selected capacity.
  grep -E "zram0.*${limit}( ?Mi?B|[^0-9])" "$fixture/log"
done
