#!/usr/bin/env bash
# Publisher ZIPs are only unpacked into private state; plugin and service never run.
set -euo pipefail
[[ $# == 3 && $(id -u) != 0 ]]
binary=$(realpath "$1")
lsfg=$(realpath "$2")
framegen=$(realpath "$3")
home=$(mktemp -d)
trap 'rm -rf -- "$home"' EXIT
mkdir -m 700 "$home/homebrew" "$home/homebrew/plugins" "$home/bin"
cat > "$home/bin/systemctl" <<'STUB'
#!/bin/sh
[ "$2" = show ] || exit 10
case "$1" in
  --user) printf 'LoadState=not-found\nActiveState=inactive\n' ;;
  --system) printf 'LoadState=loaded\nActiveState=inactive\n' ;;
  *) exit 11 ;;
esac
STUB
chmod 755 "$home/bin/systemctl"
invoke() { HOME="$home" PATH="$home/bin" "$binary" --action "$@"; }
: > "$home/not-official.zip"
! invoke decky-vendor-install "lsfg@$home/not-official.zip" --apply
! invoke decky-plugin-install "Decky LSFG-VK@$lsfg#a2187926dfb53e1813fa786d6e12a1d078638aa27153061389b755806e97338f" --apply
[[ ! -e "$home/homebrew/plugins/Decky LSFG-VK" ]]
for id in lsfg framegen; do
  if [[ "$id" == lsfg ]]; then
    name="Decky LSFG-VK"
    package=$lsfg
  else
    name=Decky-Framegen
    package=$framegen
  fi
  target="$id@$package"
  active="$home/homebrew/plugins/$name"
  backup="$home/homebrew/.steamos-toolbox-plugin-backups/$name"
  invoke decky-vendor-install "$target" --apply
  [[ -f "$active/plugin.json" ]]
  invoke decky-plugin-remove "$name" --apply
  [[ ! -e "$active" && -f "$backup/plugin.json" ]]
  invoke decky-plugin-restore "$name" --apply
  [[ -f "$active/plugin.json" && ! -e "$backup" ]]
  printf 'previous version marker\n' > "$active/previous-fixture"
  invoke decky-vendor-update "$target" --apply
  [[ ! -e "$active/previous-fixture" && -f "$backup/previous-fixture" ]]
  invoke decky-plugin-restore "$name" --apply
  [[ -f "$active/previous-fixture" && ! -e "$backup/previous-fixture" ]]
  printf 'Verified pinned %s install, park, restore, update and rollback.\n' "$id"
done
