#!/usr/bin/env bash
# Local isolated transport fixture; neither key is a trusted project key.
set -euo pipefail
[[ $# == 2 && $(id -u) != 0 ]]
binary=$(realpath "$1")
archive=$(realpath "$2")
name=$(basename "$archive" .tar.gz)
work=$(mktemp -d)
srv=""
cleanup() {
  if [[ -n "$srv" ]]; then kill "$srv" 2>/dev/null || true; wait "$srv" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT
umask 077
mkdir "$work/store" "$work/feed" "$work/steamos-toolbox-99.0.0-linux-x86_64"
openssl genpkey -algorithm ED25519 -out "$work/ed25519.pem"
openssl pkey -in "$work/ed25519.pem" -pubout -outform DER -out "$work/publisher.der"
[[ $(stat -c %s "$work/publisher.der") == 44 ]]
key=$(od -An -v -tx1 -j12 "$work/publisher.der" | tr -d ' \n')
sign() {
  "$binary" --prepare-release-manifest "$1" > "$2"
  openssl pkeyutl -sign -rawin -inkey "$work/ed25519.pem" -in "$2" -out "$3"
}
sign "$archive" "$work/current.manifest" "$work/current.sig"
pkg=steamos-toolbox-99.0.0-linux-x86_64
for program in steamos-toolbox steamos-toolbox-admin; do
  tar -xOf "$archive" "$name/$program" > "$work/$pkg/$program"
done
printf '\nfixture only\n' >> "$work/$pkg/steamos-toolbox"
tar --format=ustar -C "$work" -czf "$work/feed/$pkg.tar.gz" "$pkg"
sign "$work/feed/$pkg.tar.gz" "$work/feed/release.manifest" "$work/feed/release.sig"
rm -- "$work/ed25519.pem"
args=(--public-key "$key" --to "$work/store")
"$binary" --managed-release init "$archive" "$work/current.manifest" "$work/current.sig" "${args[@]}" --apply
store_digest() {
  find "$work/store" -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum
}
old=$(store_digest)

openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 2 -subj '/CN=Toolbox CI only CA' \
  -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign,cRLSign' \
  -keyout "$work/ca.key" -out "$work/ca.pem" 2>"$work/cert.log"
openssl req -new -newkey rsa:2048 -nodes -subj '/CN=127.0.0.1' \
  -keyout "$work/tls.key" -out "$work/tls.csr" 2>>"$work/cert.log"
printf 'subjectAltName=IP:127.0.0.1\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' > "$work/ext"
openssl x509 -req -in "$work/tls.csr" -CA "$work/ca.pem" -CAkey "$work/ca.key" \
  -CAcreateserial -days 2 -sha256 -extfile "$work/ext" -out "$work/tls.pem" 2>>"$work/cert.log"
rm -- "$work/ca.key"
python3 - "$work" <<'PY_SERVER' >"$work/server.err" 2>&1 &
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import ssl
import sys

base = Path(sys.argv[1])
cert = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
cert.load_cert_chain(base / "tls.pem", base / "tls.key")

class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        route, _, name = self.path.lstrip("/").partition("/")
        with (base / "requests").open("a") as log:
            print(self.path, file=log)
        if route == "redirect":
            self.send_response(302)
            self.send_header("Location", f"https://127.0.0.1:{self.server.server_port}/unexpected/{name}")
            self.end_headers()
            return
        if route == "oversize" and name == "release.manifest":
            self.send_response(200)
            self.send_header("Content-Length", "513")
            self.end_headers()
            self.wfile.write(b"x" * 513)
            return
        if route == "older" and name in ("release.manifest", "release.sig"):
            data = (base / name.replace("release.", "current.")).read_bytes()
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        if route not in ("ok", "corrupt", "badsig", "partial") or not name or "/" in name:
            self.send_error(404)
            return
        source = base / "feed" / name
        if not source.is_file():
            self.send_error(404)
            return
        data = source.read_bytes()
        status = 200
        if route == "badsig" and name == "release.sig":
            data = bytes(64)
        if name.endswith(".tar.gz"):
            if route == "corrupt":
                data = bytes([data[0] ^ 1]) + data[1:]
            if route == "partial":
                status = 206
        self.send_response(status)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

with HTTPServer(("127.0.0.1", 0), Fixture) as server:
    server.socket = cert.wrap_socket(server.socket, server_side=True)
    (base / "port").write_text(str(server.server_port))
    server.serve_forever()
PY_SERVER
srv=$!
for i in {1..50}; do [[ ! -s "$work/port" ]] || break; sleep .1; done
[[ -s "$work/port" ]] || { cat "$work/server.err" >&2; exit 1; }
base="https://127.0.0.1:$(cat "$work/port")"
run() {
  local route=$1
  shift
  SSL_CERT_DIR= SSL_CERT_FILE="$work/ca.pem" \
    "$binary" --managed-release fetch "$base/$route/" "${args[@]}" "$@"
}
unchanged() {
  [[ $(store_digest) == "$old" && $(find "$work/store" -mindepth 1 -maxdepth 1 | wc -l) == 2 ]]
}
openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 2 -subj '/CN=Unrelated CI CA' \
  -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign,cRLSign' \
  -keyout "$work/other.key" -out "$work/other.pem" 2>>"$work/cert.log"
rm -- "$work/other.key"
if SSL_CERT_DIR= SSL_CERT_FILE="$work/other.pem" \
  "$binary" --managed-release fetch "$base/ok/" "${args[@]}" >"$work/bad-tls" 2>&1; then
  echo 'Accepted the TLS certificate with an unrelated CA' >&2; exit 1
fi
grep -Ei 'unknown.?issuer' "$work/bad-tls"
run ok | grep -F 'Signed feed advertises 99.0.0. Archive not downloaded'
if grep -F ".tar.gz" "$work/requests"; then
  echo 'Preview unexpectedly downloaded the archive' >&2; exit 1
fi
unchanged
# Startup opt-in has its own 0600 config; default is offline without requests.
export XDG_CONFIG_HOME="$work/xdg"
export SSL_CERT_DIR= SSL_CERT_FILE="$work/ca.pem"
before=$(wc -l < "$work/requests")
"$binary" --check-startup-https | grep -F 'is disabled'
[[ $(wc -l < "$work/requests") == "$before" ]]
config="$XDG_CONFIG_HOME/steamos-toolbox/https-startup-update.json"
mkdir -p "$(dirname "$config")"
startup_config() {
  printf '{"https_directory":"%s/%s/","managed_store":"%s","public_key":"%s"}\n' "$base" "$1" "$work/store" "$key" > "$config"
}
startup_config ok
chmod 644 "$config"
if "$binary" --check-startup-https; then exit 1; fi
[[ $(wc -l < "$work/requests") == "$before" ]]
chmod 600 "$config"
"$binary" --check-startup-https | grep -F 'Verified HTTPS update metadata 99.0.0. No archive downloaded or installed.'
[[ $(tail -n "+$((before + 1))" "$work/requests") == $'/ok/release.manifest\n/ok/release.sig' ]]
startup_config badsig
if "$binary" --check-startup-https; then exit 1; fi
if grep -F ".tar.gz" "$work/requests"; then exit 1; fi
unchanged
rm "$config"
echo 'Startup HTTPS opt-in verified signature metadata only; no request by default or with weak permissions, and no archive or state change.'

for route in redirect oversize badsig corrupt partial; do
  if run "$route" --apply >"$work/rejected-$route" 2>&1; then
    echo "Accepted invalid $route update" >&2; exit 1
  fi
  unchanged
done
grep -F 'Update response exceeds its size limit.' "$work/rejected-oversize"
grep -F 'Release signature does not match' "$work/rejected-badsig"
grep -F 'Archive size or SHA-256 does not match' "$work/rejected-corrupt"
grep -F 'Update feed did not return a complete HTTPS response' "$work/rejected-partial"
if grep -E '^/unexpected/|^/badsig/.*\.tar\.gz|^/oversize/.*\.tar\.gz' "$work/requests"; then
  echo 'An untrusted path was requested' >&2; exit 1
fi
run ok --apply | grep -F 'Downloaded and activated verified release 99.0.0.'
"$binary" --managed-release status "${args[@]}" | grep -F 'Active managed release 99.0.0.'
digest=$(sha256sum "$work/feed/release.manifest")
cmp "$work/$pkg/steamos-toolbox" "$work/store/release-${digest%% *}/steamos-toolbox"
run ok --apply | grep -Fx 'No newer version in this signed feed.'
if run older --apply; then echo 'Accepted a signed downgrade' >&2; exit 1; fi
if grep -E '^/older/.*\.tar\.gz' "$work/requests"; then
  echo 'Downloaded an older archive' >&2; exit 1
fi
"$binary" --managed-release rollback "${args[@]}" --apply
"$binary" --managed-release status "${args[@]}" | grep -F 'Previous: none.'
echo 'Loopback HTTPS signed update previewed, downloaded, activated and rolled back; invalid TLS, redirects, signatures, sizes and bytes were refused.'
