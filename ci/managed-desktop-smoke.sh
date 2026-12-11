#!/bin/bash
# Use the actual packaged ELF and an ephemeral CI publisher, not a project key.
set -euo pipefail
[[ $# == 4 && $(id -u) != 0 ]]
binary=$1 archive=$2 desktop=$3 output=$4
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
umask 077
mkdir -m700 "$work/已验证 版本"
store="$work/已验证 版本"
openssl genpkey -algorithm ED25519 -out "$work/private"
openssl pkey -in "$work/private" -pubout -outform DER -out "$work/public"
[[ $(stat -c %s "$work/public") == 44 ]]
[[ $(od -An -v -tx1 -N12 "$work/public" | tr -d ' \n') == 302a300506032b6570032100 ]]
key=$(od -An -v -tx1 -j12 "$work/public" | tr -d ' \n')
sign() {
  "$binary" --prepare-release-manifest "$1" > "$1.manifest"
  openssl pkeyutl -sign -rawin -inkey "$work/private" -in "$1.manifest" -out "$1.sig"
}
from="$work/$(basename "$archive")"
cp "$archive" "$from"
sign "$from"
name=$(basename "$archive" .tar.gz)
for version in 99.0.0 100.0.0; do
  fixture="steamos-toolbox-$version-linux-x86_64"
  mkdir "$work/$fixture"
  for program in steamos-toolbox steamos-toolbox-admin; do
    tar -xOf "$archive" "$name/$program" > "$work/$fixture/$program"
  done
  # Distinguish the ELF bytes while retaining a runnable actual GUI.
  printf '%s\n' "$version" >> "$work/$fixture/steamos-toolbox"
  tar --format=ustar -C "$work" -czf "$work/$fixture.tar.gz" "$fixture"
  sign "$work/$fixture.tar.gz"
done
rm -- "$work/private"
args=(--public-key "$key" --to "$store")
manage() {
  "$binary" --managed-release "$@"
}
activate() {
  manage "$1" "$2" "$2.manifest" "$2.sig" "${args[@]}" --apply
}
selected() {
  local hash
  hash=$(sha256sum "$1.manifest")
  printf '%s/release-%s/steamos-toolbox\n' "$store" "${hash%% *}"
}
shortcut="$desktop/org.steamos_toolbox.ManagedToolbox.desktop"
untouched="$desktop/org.steamos_toolbox.Toolbox.desktop"
original=$(sha256sum "$untouched")
activate init "$from"
manage shortcut "${args[@]}"
[[ ! -e "$shortcut" ]]
manage shortcut "${args[@]}" --apply
grep -Fx "Exec=\"$binary\" --managed-release launch --public-key $key --to \"$store\"" "$shortcut"
before=$(sha256sum "$shortcut")
if manage shortcut "${args[@]}" --apply; then
  echo 'Attempted to replace the existing managed desktop shortcut' >&2; exit 1
fi
test_window() {
  xvfb-run --auto-servernum --server-args="-screen 0 1280x800x24" bash -ceu '
    app=""
    trap "if [[ -n \$app ]]; then kill \"\$app\" 2>/dev/null || true; fi" EXIT
    gio launch "$1"
    ids=$(timeout 15s xdotool search --sync --onlyvisible --name "^SteamOS Toolbox$")
    id=$(sed -n "1p" <<< "$ids")
    app=$(xdotool getwindowpid "$id")
    [[ "$app" =~ ^[1-9][0-9]*$ && "$2" -ef /proc/$app/exe ]]
    grep -Eq "^NoNewPrivs:[[:space:]]+1$" "/proc/$app/status"
    xwd -silent -id "$id" -out "$3"
    test -s "$3"
  ' bash "$shortcut" "$1" "$2"
}
test_window "$(selected "$from")" "$output/managed-A-x11.xwd"
b="$work/steamos-toolbox-99.0.0-linux-x86_64.tar.gz"
c="$work/steamos-toolbox-100.0.0-linux-x86_64.tar.gz"
activate upgrade "$b"
test_window "$(selected "$b")" "$output/managed-B-x11.xwd"
activate upgrade "$c"
test_window "$(selected "$c")" "$output/managed-C-x11.xwd"
manage rollback "${args[@]}" --apply
test_window "$(selected "$b")" "$output/managed-rollback-x11.xwd"
current=$(selected "$b")
chmod 700 "$current"
printf 'changed\n' >> "$current"
chmod 500 "$current"
if manage launch "${args[@]}" --version; then
  echo 'Tampered stored executable unexpectedly started' >&2; exit 1
fi
[[ $(sha256sum "$shortcut") == "$before" && $(sha256sum "$untouched") == "$original" ]]
echo 'One unchanged desktop shortcut launched the verified X11 window across three releases and rollback; altered program refused.'
