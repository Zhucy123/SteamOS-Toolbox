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
  "$version" "$name" "$(stat -c %s "$archive")" "$1" > "$work/manifest"
openssl pkeyutl -sign -rawin -inkey "$work/private.pem" -in "$work/manifest" -out "$work/signature"
rm -- "$work/private.pem"
"$binary" --verify-release "$archive" "$work/manifest" "$work/signature" --public-key "$key" | grep -F "Verified SteamOS Toolbox $version"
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
echo 'Actual release archive and independently generated Ed25519 test signature verified; corrupted copy rejected.'
if "$binary" --stage-release "$work/$name" "$work/manifest" "$work/signature" --public-key "$key" --to "$work/bad-stage"; then
  echo 'Corrupted archive unexpectedly staged' >&2
  exit 1
fi
[[ ! -e "$work/bad-stage" ]]
echo 'Signed package binaries staged without aliases, existing destination and corrupt inputs refused.'
