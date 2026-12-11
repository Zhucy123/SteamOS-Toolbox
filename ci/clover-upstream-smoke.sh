#!/usr/bin/env bash
# Examine official release contents without executing or mounting any of them.
set -euo pipefail
[[ $# == 2 && $(id -u) != 0 ]]
tool=$(realpath "$1")
zip=$(realpath "$2")
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch/home"
mkdir -m 700 "$HOME"
"$tool" --action clover-upstream-stage "$zip"
root="$HOME/.steamos-toolbox-drafts"
test ! -e "$root"
"$tool" --action clover-upstream-stage "$zip" --apply
python3 - "$zip" "$root" <<'PY'
import hashlib
import json
import pathlib
import sys
import zipfile

zip_path, root = map(pathlib.Path, sys.argv[1:])
stage, = root.glob('clover-upstream-*')
assert stage.stat().st_mode & 0o777 == 0o700
tree = stage / 'EFI' / 'CLOVER'
names = {
    p.relative_to(tree).as_posix(): p
    for p in tree.rglob('*')
    if p.is_file()
}
assert not (stage / 'EFI' / 'BOOT').exists()
assert not (tree / 'config.plist').exists()
assert {'CLOVERX64.efi', 'drivers/UEFI/FSInject.efi', 'config-sample.plist'} <= names.keys()
assert len(names) > 10
prefix = 'CloverV2/EFI/CLOVER/'
receipt = json.loads((stage / 'clover-upstream-v1.json').read_bytes())
assert receipt['archive_sha256'] == hashlib.sha256(zip_path.read_bytes()).hexdigest()
with zipfile.ZipFile(zip_path) as f:
    upstream = {
        n[len(prefix):] for n in f.namelist()
        if n.startswith(prefix) and not n.endswith('/')
    }
    excluded = ('drivers/BIOS/', 'drivers/off/BIOS/', 'tools/', 'OEM/')
    assert set(names) == {n for n in upstream if not n.startswith(excluded)}
    for name, path in names.items():
        assert not path.is_symlink() and path.stat().st_mode & 0o777 == 0o600
        assert path.read_bytes() == f.read(prefix + name)
        assert receipt['files_sha256'][name] == hashlib.sha256(path.read_bytes()).hexdigest()
assert sorted(receipt['files_sha256']) == sorted(names)
PY
mkdir "$scratch/changed" "$scratch/link"
cp "$zip" "$scratch/changed/CloverV2-5176.zip"
printf '\000' | dd of="$scratch/changed/CloverV2-5176.zip" bs=1 conv=notrunc status=none
ln -s "$zip" "$scratch/link/CloverV2-5176.zip"
for bad in "$scratch"/{changed,link}/CloverV2-5176.zip; do
  if "$tool" --action clover-upstream-stage "$bad" --apply; then
    echo 'Modified ZIP or symlink must not stage' >&2
    exit 1
  fi
done
test "$(find "$root" -mindepth 1 -maxdepth 1 | wc -l)" = 1
candidate=$("$tool" --action clover-upstream-candidate "$zip" --apply)
[[ "$candidate" == "Done. $root/clover-vendor-"* ]]
candidate=${candidate#Done. }
test -f "$candidate/snapshot-v1.json"
grep -F '<integer>-1</integer>' "$candidate/CLOVER/config.plist"
cmp "$candidate/CLOVER/drivers/UEFI/FSInject.efi" "$root"/clover-upstream-*/EFI/CLOVER/drivers/UEFI/FSInject.efi
id=${candidate##*/}
"$tool" --action clover-tree-replace "/esp|$id|esp-files-TEST00"
if "$tool" --action clover-restore-missing "/esp|$id|esp-files-TEST00"; then
  echo 'Official candidate must not be accepted as a restoration backup' >&2
  exit 1
fi
echo 'Official Clover 5176 UEFI payload staged byte-for-byte without any EFI writes.'

# Create a disposable, checksum-verified two-file legacy backup. The old
# binary and automatic boot settings are only fixture bytes, never installed.
legacy="$root/clover-OLDMENU"
mkdir -m 700 "$legacy"
python3 - "$legacy" <<'PY_LEGACY'
import hashlib, json, pathlib, plistlib, sys
path = pathlib.Path(sys.argv[1])
loader = b"legacy fixture, never executed"
config = plistlib.dumps({"Boot": {"Timeout": 3, "DefaultVolume": "SteamOS & Windows", "DefaultLoader": "untrusted.efi"},
                         "GUI": {"Theme": "embedded", "TextOnly": True, "ScreenResolution": "1920x1200"},
                         "Drivers": ["untrusted.efi"]})
(path / "CLOVERX64.efi").write_bytes(loader)
(path / "config.plist").write_bytes(config)
(path / "checks.json").write_text(json.dumps({"files": [hashlib.sha512(data).hexdigest() for data in (loader, config)]}))
PY_LEGACY
before=$(sha512sum -- "$legacy"/*)
count=$(find "$root" -mindepth 1 -maxdepth 1 | wc -l)
"$tool" --action clover-upstream-migrate "$zip|clover-OLDMENU"
[[ $(find "$root" -mindepth 1 -maxdepth 1 | wc -l) == "$count" ]]
migrated=$("$tool" --action clover-upstream-migrate "$zip|clover-OLDMENU" --apply)
[[ "$migrated" == "Done. $root/clover-vendor-"* ]]
migrated=${migrated#Done. }
python3 - "$candidate/CLOVER" "$migrated/CLOVER" <<'PY_MENU'
import pathlib, plistlib, sys
base, migrated = map(pathlib.Path, sys.argv[1:])
paths = lambda d: {p.relative_to(d) for p in d.rglob("*") if p.is_file()}
assert paths(base) == paths(migrated)
for path in paths(base) - {pathlib.Path("config.plist")}:
    assert (base / path).read_bytes() == (migrated / path).read_bytes()
assert plistlib.loads((migrated / "config.plist").read_bytes()) == {
    "Boot": {"Timeout": -1, "DefaultVolume": "SteamOS & Windows"},
    "GUI": {"TextOnly": False, "Theme": "embedded"},
}
PY_MENU
display=$("$tool" --action clover-upstream-migrate-display "$zip|clover-OLDMENU" --apply)
[[ "$display" == "Done. $root/clover-vendor-"* ]]
display=${display#Done. }
python3 - "$migrated/CLOVER/config.plist" "$display/CLOVER/config.plist" <<'PY_DISPLAY'
import pathlib, plistlib, sys
original, display = [plistlib.loads(pathlib.Path(name).read_bytes()) for name in sys.argv[1:]]
original["GUI"]["ScreenResolution"] = "1920x1200"
assert original == display
PY_DISPLAY
[[ $(sha512sum -- "$legacy"/*) == "$before" ]]
printf 'edited source' >> "$legacy/config.plist"
if "$tool" --action clover-upstream-migrate "$zip|clover-OLDMENU" --apply; then exit 1; fi
[[ $(find "$root" -mindepth 1 -maxdepth 1 | wc -l) == $((count + 2)) ]]
echo 'Legacy Clover preferences migrated to the pinned official tree; menu with and without explicit resolution, no auto boot or EFI write.'
