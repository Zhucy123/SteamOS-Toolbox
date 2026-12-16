#!/usr/bin/env bash
# Keep the GTK compatibility package separate from the normal Slint build.
set -euo pipefail
cd "$(dirname "$0")/.."
if ! command -v cargo >/dev/null && [[ -x target/devtools/cargo/bin/cargo && -f target/env ]]; then
    source target/env
fi
export LC_ALL=C.UTF-8 PYTHONDONTWRITEBYTECODE=1 PYTHONHASHSEED=0
python=${PYTHON:-python3}
out=${CLASSIC_OUTPUT:-"$PWD/dist/classic"}
[[ ! -L "$out" ]] || { echo "Expected a real output directory." >&2; exit 2; }
mkdir -p "$out"
out=$(realpath "$out")
name=SteamOS-Toolbox-Classic
archive="$name-$(uname -m).tar.gz"
for path in "$name" "$archive" "$archive.sha256"; do
    if [[ -e "$out/$path" || -L "$out/$path" ]]; then
        echo "Output already exists. Choose a fresh CLASSIC_OUTPUT directory." >&2
        exit 2
    fi
done
stage=$(mktemp -d "$out/.build.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
export CLASSIC_STAGE="$stage"
"$python" -c "import gi, PyInstaller; gi.require_version('Gtk', '3.0'); from gi.repository import Gtk"
"$python" classic/extract.py "$stage/view.py" "$@"
cp classic/{app,routes,backend}.py "$stage/"
cargo build --release --locked --no-default-features --bin steamos-toolbox-classic --bin steamos-toolbox-classic-admin
bin="${CARGO_TARGET_DIR:-target}${CARGO_BUILD_TARGET:+/$CARGO_BUILD_TARGET}/release/steamos-toolbox-classic"
install -m755 "$bin" "$stage/"
"$python" -m PyInstaller --log-level=WARN --distpath "$stage/dist" --workpath "$stage/work" classic/classic.spec
bundle="$stage/dist/$name"
install -m755 "$bin" "$bin-admin" "$bundle/"
install -m644 LICENSE "$bundle/"
install -m644 classic/README.md "$bundle/README.md"
"$python" classic/notices.py "$bundle"
(
    cd "$bundle"
    find . -type f ! -name SHA256SUMS -print0 | LC_ALL=C sort -z | xargs -0 sha256sum >SHA256SUMS
    sha256sum --quiet --strict -c SHA256SUMS
)
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -C "$stage/dist" -cf - "$name" \
    | gzip -n >"$stage/$archive"
mv -T "$bundle" "$out/$name"
mv -T "$stage/$archive" "$out/$archive"
(cd "$out" && sha256sum "$archive" | tee "$archive.sha256")
