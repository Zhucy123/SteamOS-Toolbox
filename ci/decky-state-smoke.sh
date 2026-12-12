#!/usr/bin/env bash
# Ordinary-user data only. No installed service, plugins, logs, or profile.
set -euo pipefail
[[ $# == 1 && $(id -u) != 0 ]]
tool=$(realpath "$1")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export HOME="$work/home"
mkdir -m 700 "$HOME"
mkdir -p "$HOME/homebrew/"{settings/example,data/example/empty,services,plugins,logs}
printf 'settings fixture\n' > "$HOME/homebrew/settings/example/settings.json"
printf 'runtime fixture\n' > "$HOME/homebrew/data/example/stored"
for item in services/PluginLoader plugins/do-not-copy logs/do-not-copy; do
  printf 'excluded fixture\n' > "$HOME/homebrew/$item"
done
ln -s /tmp "$HOME/homebrew/plugins/link-not-inspected"
chmod 700 "$HOME/homebrew/data/example/stored"
"$tool" --decky-state-backup
[[ ! -e "$HOME/.steamos-toolbox-drafts" ]]
"$tool" --decky-state-backup --apply
root="$HOME/.steamos-toolbox-drafts"
backup=$(find "$root" -maxdepth 1 -name 'decky-state-*' -type d -printf '%f\n')
[[ "$backup" =~ ^decky-state-[A-Za-z0-9]{5,24}$ ]]
"$tool" --decky-state-rehearse "$backup" --apply
rehearsed=$(find "$root" -maxdepth 1 -name 'decky-state-rehearsal-*' -type d)
for folder in settings data; do
  diff -r "$HOME/homebrew/$folder" "$rehearsed/DeckyState/$folder"
done
[[ $(stat -c %a "$rehearsed/DeckyState/data/example/stored") == 600 ]]
[[ $(find "$rehearsed/DeckyState" -mindepth 1 -maxdepth 1 | wc -l) == 2 ]]
printf 'tampered\n' > "$root/$backup/DeckyState/data/example/stored"
if "$tool" --decky-state-rehearse "$backup" --apply; then exit 1; fi
ln -s "$HOME/homebrew/services/PluginLoader" "$HOME/homebrew/data/example/link"
if "$tool" --decky-state-backup --apply; then exit 1; fi
rm "$HOME/homebrew/data/example/link"
ln "$HOME/homebrew/data/example/stored" "$HOME/homebrew/data/example/hardlink"
if "$tool" --decky-state-backup --apply; then exit 1; fi
[[ $(find "$root" -mindepth 1 -maxdepth 1 -type d | wc -l) == 2 ]]
grep -Fxq 'runtime fixture' "$HOME/homebrew/data/example/stored"
grep -Fxq 'excluded fixture' "$HOME/homebrew/services/PluginLoader"
echo 'Decky settings and runtime data backed up and rehearsed; loader, plugins, logs and live files untouched.'
for op in --decky-state-restore --decky-state-park --decky-state-reapply; do
  "$tool" "$op" "$backup" settings | grep -F 'No changes made.'
  if "$tool" "$op" "$backup" logs --apply; then exit 1; fi
done
