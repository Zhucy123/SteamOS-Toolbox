#!/usr/bin/env bash
# This ephemeral CI key is not a project key. No signing material is uploaded.
set -euo pipefail
[[ $# == 2 ]]
binary=$(realpath "$1")
archive=$(realpath "$2")
name=${archive##*/}
version=${name#steamos-toolbox-}
version=${version%-linux-x86_64.tar.gz}
[[ "$name" == "steamos-toolbox-$version-linux-x86_64.tar.gz" ]]
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
umask 077
openssl genpkey -algorithm ED25519 -out "$work/private.pem"
openssl pkey -in "$work/private.pem" -pubout -outform DER -out "$work/public.der"
# Ed25519 SubjectPublicKeyInfo from OpenSSL is 12 header + 32 raw key bytes.
[[ $(stat -c %s "$work/public.der") == 44 ]]
[[ $(od -An -tx1 -N12 "$work/public.der" | tr -d ' \n') == 302a300506032b6570032100 ]]
key=$(od -An -v -tx1 -j12 "$work/public.der" | tr -d ' \n')
set -- $(sha256sum "$archive")
printf 'SteamOS Toolbox release manifest v1\ntarget=linux-x86_64\nversion=%s\narchive=%s\nsize=%s\nsha256=%s\n' \
  "$version" "$name" "$(stat -c %s "$archive")" "$1" > "$work/independent-manifest"
"$binary" --prepare-release-manifest "$archive" > "$work/manifest"
cmp "$work/manifest" "$work/independent-manifest"
openssl pkeyutl -sign -rawin -inkey "$work/private.pem" -in "$work/manifest" -out "$work/signature"
"$binary" --verify-release "$archive" "$work/manifest" "$work/signature" --public-key "$key" | grep -F "Verified SteamOS Toolbox $version"
feed="$work/feed"
"$binary" --stage-release-feed "$archive" "$work/manifest" "$work/signature" --public-key "$key" --to "$feed"
test ! -e "$feed"
"$binary" --stage-release-feed "$archive" "$work/manifest" "$work/signature" --public-key "$key" --to "$feed" --apply
cmp "$work/manifest" "$feed/release.manifest"
cmp "$work/signature" "$feed/release.sig"
cmp "$archive" "$feed/$name"
if "$binary" --stage-release-feed "$archive" "$work/manifest" "$work/signature" --public-key "$key" --to "$feed" --apply; then
  echo 'Existing private release feed was overwritten' >&2
  exit 1
fi
[[ $(find "$feed" -mindepth 1 -maxdepth 1 | wc -l) == 3 ]]
echo 'Verified offline update directory matches the actual signed release archive and refuses overwrite.'
# Exercise the public, full offline install separately from desktop-only management.
full="$work/offline install"
install_feed() {
  "$binary" --install-release-feed "$1" --public-key "$2" --to "$3" "${@:4}"
}
install_feed "$feed" "$key" "$full" | grep -F 'Preview only'
test ! -e "$full"
reject_install() {
  if install_feed "$1" "$2" "$3" --apply; then
    echo 'Unsafe or incomplete offline installation unexpectedly accepted' >&2
    exit 1
  fi
}
ln -s "$feed" "$work/linked-feed"
reject_install "$work/linked-feed" "$key" "$full"
reject_install "$feed" "$key" "$feed/installed"
reject_install "$feed" "$(printf '%064d' 0)" "$full"
mkdir -m 755 "$work/shared"
reject_install "$feed" "$key" "$work/shared/unsafe"
test ! -e "$work/shared/unsafe"
ln -s "$work/missing" "$full"
reject_install "$feed" "$key" "$full"
[[ -L "$full" && ! -e "$work/missing" ]]
unlink "$full"
cp -r "$feed" "$work/corrupt"
chmod 600 "$work/corrupt/$name"
printf 'invalid' >> "$work/corrupt/$name"
reject_install "$work/corrupt" "$key" "$full"
mv "$work/corrupt/$name" "$work/corrupt/changed"
ln -s "$archive" "$work/corrupt/$name"
reject_install "$work/corrupt" "$key" "$full"
test ! -e "$full"
install_feed "$feed" "$key" "$full" --apply | grep -F "Installed private Toolbox release $version"
reject_install "$feed" "$key" "$full"
[[ $(stat -c %a "$full") == 700 && $(stat -c %a "$full/licenses") == 700 ]]
[[ $(find "$full" -mindepth 1 | wc -l) == 14 ]]
for f in steamos-toolbox steamos-toolbox-admin README.md ROADMAP.md FEATURES.md PARITY.md COMPATIBILITY.md TEST-PLAN.md LICENSE licenses/LicenseRef-Slint-Royalty-free-2.0.md licenses/OFL-Toolbox-UI-SC.txt; do
  [[ -f "$full/$f" && ! -L "$full/$f" ]]
  mode=400
  if [[ $f == steamos-toolbox* ]]; then mode=500; fi
  [[ $(stat -c %a "$full/$f") == "$mode" ]]
  tar -xOf "$archive" "${name%.tar.gz}/$f" | cmp "$full/$f" -
done
for f in steamdeck-toolbox clover-settings; do
  [[ $(readlink "$full/$f") == steamos-toolbox ]]
done
# Launch only our own freshly built desktop CLI, never the helper.
"$full/steamdeck-toolbox" --version | grep -Fx "SteamOS Toolbox $version"
"$full/clover-settings" --inspect clover --en | grep -F 'Clover boot settings'
echo 'Complete offline installation verified against the original package and both aliases.'
staged="$work/staged"
"$binary" --stage-release "$archive" "$work/manifest" "$work/signature" --public-key "$key" --to "$staged"
[[ $(stat -c '%a' "$staged") == 700 ]]
for program in steamos-toolbox steamos-toolbox-admin; do
  [[ -f "$staged/$program" && ! -L "$staged/$program" && $(stat -c '%a' "$staged/$program") == 500 ]]
  tar -xOf "$archive" "${name%.tar.gz}/$program" | cmp "$staged/$program" -
done
[[ $(find "$staged" -mindepth 1 -maxdepth 1 | wc -l) == 2 ]]
if "$binary" --stage-release "$archive" "$work/manifest" "$work/signature" --public-key "$key" --to "$staged"; then
  echo 'Existing staging directory was replaced' >&2
  exit 1
fi
cp -- "$archive" "$work/$name"
printf '\000' | dd of="$work/$name" bs=1 seek=0 count=1 conv=notrunc status=none
if "$binary" --verify-release "$work/$name" "$work/manifest" "$work/signature" --public-key "$key"; then
  echo 'Corrupted archive unexpectedly passed' >&2
  exit 1
fi
mkdir "$work/bad-trailer" "$work/bad-crc" "$work/link" "$work/tar-tail"
cp "$archive" "$work/bad-trailer/$name"
printf 'not part of this gzip stream' >> "$work/bad-trailer/$name"
cp "$archive" "$work/bad-crc/$name"
python3 - "$work/bad-crc/$name" <<'PY_CRC'
import sys
with open(sys.argv[1], 'r+b') as f:
    f.seek(-8, 2)
    old = f.read(1)[0]
    f.seek(-8, 2)
    f.write(bytes([old ^ 1]))
PY_CRC
ln -s "$archive" "$work/link/$name"
{ gzip -dc "$archive"; printf 'unapproved tar data after the terminator'; } | gzip -c > "$work/tar-tail/$name"
wrong_version="$work/steamos-toolbox-99.0.0-beta.2-linux-x86_64.tar.gz"
cp "$archive" "$wrong_version"
for bad in "$work"/{bad-trailer,bad-crc,link,tar-tail}/"$name" "$work/$name" "$wrong_version"; do
  if "$binary" --prepare-release-manifest "$bad" > "$work/rejected-manifest"; then
    echo 'Malformed or symlinked package produced signing input' >&2
    exit 1
  fi
  test ! -s "$work/rejected-manifest"
done
echo 'Canonical signing input matches an independent manifest; bad gzip CRC, trailing data and symlinks refused.'
echo 'Actual release archive and independently generated Ed25519 test signature verified; corrupted copy rejected.'
if "$binary" --stage-release "$work/$name" "$work/manifest" "$work/signature" --public-key "$key" --to "$work/bad-stage"; then
  echo 'Corrupted archive unexpectedly staged' >&2
  exit 1
fi
[[ ! -e "$work/bad-stage" ]]
# Sign intentionally invalid test bytes. Authentication alone cannot waive gzip integrity.
trailer="$work/bad-trailer/$name"
printf 'SteamOS Toolbox release manifest v1\ntarget=linux-x86_64\nversion=%s\narchive=%s\nsize=%s\nsha256=%s\n' \
  "$version" "$name" "$(stat -c %s "$trailer")" "$(sha256sum "$trailer" | cut -d' ' -f1)" > "$work/bad-trailer/release.manifest"
openssl pkeyutl -sign -rawin -inkey "$work/private.pem" -in "$work/bad-trailer/release.manifest" -out "$work/bad-trailer/release.sig"
reject_install "$work/bad-trailer" "$key" "$work/bad-full"
if "$binary" --stage-release "$trailer" "$work/bad-trailer/release.manifest" "$work/bad-trailer/release.sig" --public-key "$key" --to "$work/bad-pair"; then
  exit 1
fi
[[ ! -e "$work/bad-full" && ! -e "$work/bad-pair" ]]
echo 'Signed package binaries staged without aliases, existing destination and corrupt inputs refused.'


# A second signed fixture differs by one byte in the desktop program. Never run
# either selected copy; this checks atomic selection and rollback by exact bytes.
next_version=99.0.0
next_pkg="steamos-toolbox-$next_version-linux-x86_64"
next="$work/$next_pkg.tar.gz"
# A correctly signed pair of binaries is enough for the old stage command
# but must never be published as a complete installation.
mkdir -m 700 "$work/selection" "$work/$next_pkg"
tar -xOf "$archive" "${name%.tar.gz}/steamos-toolbox" > "$work/$next_pkg/steamos-toolbox"
tar -xOf "$archive" "${name%.tar.gz}/steamos-toolbox-admin" > "$work/$next_pkg/steamos-toolbox-admin"
printf '\n' >> "$work/$next_pkg/steamos-toolbox"
tar --format=ustar -C "$work" -czf "$next" "$next_pkg"
set -- $(sha256sum "$next")
printf 'SteamOS Toolbox release manifest v1\ntarget=linux-x86_64\nversion=%s\narchive=%s\nsize=%s\nsha256=%s\n' \
  "$next_version" "$next_pkg.tar.gz" "$(stat -c %s "$next")" "$1" > "$work/manifest-next"
openssl pkeyutl -sign -rawin -inkey "$work/private.pem" -in "$work/manifest-next" -out "$work/signature-next"
"$binary" --stage-release-feed "$next" "$work/manifest-next" "$work/signature-next" --public-key "$key" --to "$work/incomplete" --apply
reject_install "$work/incomplete" "$key" "$work/partial"
test ! -e "$work/partial"
wrong_pkg=steamos-toolbox-98.0.0-linux-x86_64
wrong="$work/$wrong_pkg.tar.gz"
mkdir -m 700 "$work/$wrong_pkg"
cp "$work/$next_pkg/"steamos-toolbox* "$work/$wrong_pkg/"
tar --format=ustar -C "$work" -czf "$wrong" "$wrong_pkg"
"$binary" --prepare-release-manifest "$wrong" > "$work/manifest-wrong"
openssl pkeyutl -sign -rawin -inkey "$work/private.pem" -in "$work/manifest-wrong" -out "$work/signature-wrong"
beta_pkg=steamos-toolbox-99.1.0-beta.1-linux-x86_64
beta="$work/$beta_pkg.tar.gz"
mkdir -m 700 "$work/$beta_pkg"
cp "$work/$next_pkg/"steamos-toolbox* "$work/$beta_pkg/"
tar --format=ustar -C "$work" -czf "$beta" "$beta_pkg"
"$binary" --prepare-release-manifest "$beta" > "$work/manifest-beta"
openssl pkeyutl -sign -rawin -inkey "$work/private.pem" -in "$work/manifest-beta" -out "$work/signature-beta"
last_version=100.0.0
last_pkg="steamos-toolbox-$last_version-linux-x86_64"
last="$work/$last_pkg.tar.gz"
mkdir -m 700 "$work/$last_pkg"
cp "$work/$next_pkg/"steamos-toolbox* "$work/$last_pkg/"
printf '\n' >> "$work/$last_pkg/steamos-toolbox"
tar --format=ustar -C "$work" -czf "$last" "$last_pkg"
"$binary" --prepare-release-manifest "$last" > "$work/manifest-last"
openssl pkeyutl -sign -rawin -inkey "$work/private.pem" -in "$work/manifest-last" -out "$work/signature-last"
rm -- "$work/private.pem"
selection="$work/selection/selected-steamos-toolbox"
"$binary" --select-release "$archive" "$work/manifest" "$work/signature" --public-key "$key" --to "$work/selection"
cmp "$selection" "$staged/steamos-toolbox"
if "$binary" --select-release "$next" "$work/manifest-next" "$work/signature-next" --public-key "$key" --to "$work/selection" --replace "$next" "$work/manifest-next" "$work/signature-next"; then
  echo 'Selection without the matching current release succeeded' >&2
  exit 1
fi
cmp "$selection" "$staged/steamos-toolbox"
current=("$archive" "$work/manifest" "$work/signature")
newer=("$next" "$work/manifest-next" "$work/signature-next")
beta_release=("$beta" "$work/manifest-beta" "$work/signature-beta")
upgrade() {
  local -a incoming=("$1" "$2" "$3")
  shift 3
  "$binary" --upgrade-release "${incoming[@]}" --public-key "$key" --to "$work/selection" --replace "$@"
}
cache="$work/cache"
mkdir -m 700 "$cache"
cached() {
  "$binary" --check-cached-update "$cache" --public-key "$key" --to "$work/selection" --current "$@"
}
copy_into_cache() {
  cp -- "$1" "$cache/${1##*/}"
  cp -- "$2" "$cache/${1##*/}.manifest"
  cp -- "$3" "$cache/${1##*/}.sig"
}
cached "${current[@]}" | grep -F 'No newer compatible package'
copy_into_cache "$wrong" "$work/manifest-wrong" "$work/signature-wrong"
copy_into_cache "${newer[@]}"
copy_into_cache "${beta_release[@]}"
cached "${current[@]}" | grep -F 'Verified cached update 99.1.0-beta.1.'
startup_config="$work/startup-config"
startup_check() {
  XDG_CONFIG_HOME="$startup_config" "$binary" --check-startup-cache
}
startup_check | grep -F 'Startup cache check is disabled.'
[[ ! -e "$startup_config" ]]
mkdir -m 700 -p "$startup_config/steamos-toolbox"
startup_file="$startup_config/steamos-toolbox/offline-startup-update.json"
python3 - "$cache" "$work/selection" "$key" "${current[@]}" > "$startup_file" <<'PY_STARTUP'
import json
import sys
fields = ("cache", "selection", "public_key", "current_archive", "current_manifest", "current_signature")
print(json.dumps(dict(zip(fields, sys.argv[1:]))))
PY_STARTUP
[[ $(stat -c %a "$startup_file") == 600 ]]
startup_before=$(sha256sum "$startup_file" "$selection" "$cache"/*)
startup_check | grep -F 'Verified startup cache update 99.1.0-beta.1. Nothing was installed.'
[[ $(sha256sum "$startup_file" "$selection" "$cache"/*) == "$startup_before" ]]
chmod 644 "$startup_file"
if startup_check; then
  echo 'Startup check accepted config readable by other users' >&2
  exit 1
fi
chmod 600 "$startup_file"
mv "$startup_file" "$work/actual-startup-config"
ln -s "$work/actual-startup-config" "$startup_file"
if startup_check; then
  echo 'Startup check followed a config symlink' >&2
  exit 1
fi
rm -- "$startup_file"
startup_check | grep -F 'Startup cache check is disabled.'
echo 'Explicit private startup config located a real signed update; disabled by default, unsafe config refused and all inputs unchanged.'

if cached "${newer[@]}"; then
  echo 'Cache accepted a mismatching baseline' >&2
  exit 1
fi
rm -- "$cache/${beta##*/}.sig"
if cached "${current[@]}"; then
  echo 'Cache silently fell back from an incomplete newest package' >&2
  exit 1
fi
head -c 64 /dev/zero > "$cache/${beta##*/}.sig"
if cached "${current[@]}"; then
  echo 'Cache accepted an invalid signature' >&2
  exit 1
fi
rm -- "$cache/${beta##*/}.sig"
ln -s -- "$work/signature-beta" "$cache/${beta##*/}.sig"
if cached "${current[@]}"; then
  echo 'Cache followed a symbolic link' >&2
  exit 1
fi
mkdir -m 700 "$work/oversized-cache"
for n in {1..129}; do touch "$work/oversized-cache/$n"; done
if "$binary" --check-cached-update "$work/oversized-cache" --public-key "$key" --to "$work/selection" --current "${current[@]}"; then
  echo 'Cache exceeded the entry bound' >&2
  exit 1
fi
cmp "$selection" "$staged/steamos-toolbox"
echo 'Offline cache selected the newest signed compatible package without writing; incomplete, linked and mismatched packages refused.'
upgrade "${newer[@]}" "${current[@]}" | grep -F "No changes to selected desktop"
cmp "$selection" "$staged/steamos-toolbox"
if upgrade "${newer[@]}" "$wrong" "$work/manifest-wrong" "$work/signature-wrong" --apply 2>"$work/mismatch-log"; then
  echo 'Upgrade accepted signed package not matching the selected current desktop' >&2
  exit 1
fi
grep -F 'Selected desktop does not match the verified current package' "$work/mismatch-log"
cmp "$selection" "$staged/steamos-toolbox"
upgrade "${newer[@]}" "${current[@]}" --apply
cmp "$selection" "$work/$next_pkg/steamos-toolbox"
cached "${newer[@]}" | grep -F 'No newer compatible package'
chmod 755 "$cache"
if cached "${newer[@]}"; then
  echo 'Cache accepted a non-private directory' >&2
  exit 1
fi
chmod 700 "$cache"

if upgrade "${current[@]}" "${newer[@]}" --apply; then
  echo 'Upgrade unexpectedly accepted a downgrade' >&2
  exit 1
fi
if upgrade "${newer[@]}" "${newer[@]}" --apply; then
  echo 'Upgrade unexpectedly accepted the same version' >&2
  exit 1
fi
if upgrade "${beta_release[@]}" "${newer[@]}" --apply; then
  echo 'Upgrade unexpectedly switched from stable to beta' >&2
  exit 1
fi
cmp "$selection" "$work/$next_pkg/steamos-toolbox"
echo 'Offline signed upgrade preview and apply passed; older, equal, stable-to-beta and mismatched selections refused.'
"$binary" --select-release "$archive" "$work/manifest" "$work/signature" --public-key "$key" --to "$work/selection" --replace "$next" "$work/manifest-next" "$work/signature-next"
cmp "$selection" "$staged/steamos-toolbox"
[[ $(find "$work/selection" -mindepth 1 -maxdepth 1 | wc -l) == 1 && $(stat -c %a "$selection") == 500 ]]
echo 'Verified desktop selection and exact rollback succeeded; mismatched current release refused; no administrator executable selected.'

managed="$work/managed"
mkdir -m 700 "$managed"
manage() {
  local operation="$1"
  shift
  local -a bundle=()
  if [[ "$operation" == init || "$operation" == upgrade ]]; then
    bundle=("$1" "$2" "$3")
    shift 3
  fi
  "$binary" --managed-release "$operation" "${bundle[@]}" --public-key "$key" --to "$managed" "$@"
}
manage init "${current[@]}" | grep -F 'Verified (not activated)'
[[ -z $(ls -A "$managed") ]]
manage init "${current[@]}" --apply
manage status | grep -F "Active managed release $version. Previous: none."
manage upgrade "${newer[@]}" --apply
manage status | grep -F "Active managed release $next_version. Previous: $version."
if manage upgrade "${beta_release[@]}" --apply; then
  echo 'Managed release accepted stable to beta' >&2
  exit 1
fi
manage rollback --apply
manage status | grep -F "Active managed release $version. Previous: none."
for entry in "$managed"/release-*; do
  [[ ! -e "$entry/steamos-toolbox-admin" ]]
done
hash=$(sha256sum "$work/manifest")
cmp "$staged/steamos-toolbox" "$managed/release-${hash%% *}/steamos-toolbox"
echo 'Managed release kept the authenticated baseline with the desktop and atomically restored the prior receipt; no administrator executable was installed.'
manage launch --version | grep -Fx "SteamOS Toolbox $version"
if manage launch --apply; then
  echo 'Managed launch accepted an unsupported flag' >&2
  exit 1
fi
echo 'Managed launcher ran the authenticated packaged ELF through its verified descriptor.'

# Use a single managed startup config across A -> B -> C and rollback.
cache="$work/managed-cache"
mkdir -m 700 "$cache"
printf '{"cache":"%s","managed_store":"%s","public_key":"%s"}\n' \
  "$cache" "$managed" "$key" > "$startup_file"
configuration_hash=$(sha256sum "$startup_file")
last_release=("$last" "$work/manifest-last" "$work/signature-last")
state_fingerprint() {
  {
    find "$managed" "$cache" -printf '%p\t%y\t%m\t%l\n' | LC_ALL=C sort
    find "$managed" "$cache" -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum
    sha256sum "$startup_file"
  } | sha256sum
}
expect_managed_startup() {
  local snapshot output
  snapshot=$(state_fingerprint)
  output=$(startup_check) || return 1
  grep -F "$1" <<< "$output" || return 1
  [[ $(state_fingerprint) == "$snapshot" && $(sha256sum "$startup_file") == "$configuration_hash" ]]
}
copy_into_cache "${newer[@]}"
expect_managed_startup "Verified startup cache update $next_version. Nothing was installed."
manage upgrade "${newer[@]}" --apply
expect_managed_startup 'No newer compatible startup cache package.'
copy_into_cache "${last_release[@]}"
expect_managed_startup "Verified startup cache update $last_version. Nothing was installed."
manage upgrade "${last_release[@]}" --apply
expect_managed_startup 'No newer compatible startup cache package.'
manage rollback --apply
expect_managed_startup "Verified startup cache update $last_version. Nothing was installed."

# A valid-looking cache does not mask an invalid receipt and vice versa.
last_sig="$cache/${last##*/}.sig"
mv "$last_sig" "$work/healthy-cache-sig"
head -c 64 /dev/zero > "$last_sig"
before_bad=$(state_fingerprint)
if startup_check; then
  echo 'Managed check accepted a bad candidate signature' >&2
  exit 1
fi
[[ $(state_fingerprint) == "$before_bad" ]]
mv "$work/healthy-cache-sig" "$last_sig"
receipt="$managed/managed-release-v1.json"
cp "$receipt" "$work/healthy-receipt"
printf '{"active":"%064d","previous":null}\n' 0 > "$receipt"
before_bad=$(state_fingerprint)
if startup_check; then
  echo 'Managed check accepted an invalid receipt' >&2
  exit 1
fi
[[ $(state_fingerprint) == "$before_bad" ]]
cp "$work/healthy-receipt" "$receipt"
expect_managed_startup "Verified startup cache update $last_version. Nothing was installed."
echo 'One unchanged managed startup config followed three signed releases and rollback; invalid inputs were refused without writes.'
