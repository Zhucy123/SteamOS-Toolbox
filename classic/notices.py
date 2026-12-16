"""Include local license notices for bundled Debian runtime libraries."""
from pathlib import Path
import importlib.metadata
import re
import shutil
import sys

root = Path(sys.argv[1])
dest = root / "notices"
dest.mkdir()
names = {p.name for p in (root / "_internal").rglob("*") if p.is_file()}
# Debian's runtime packages own the GI typelibs and shared objects.
packages = {"python3-gi", "adwaita-icon-theme", "hicolor-icon-theme", "libgtk-3-common",
            "libgtk-3-0t64", "libglib2.0-0t64", "libgirepository-1.0-1", "libgdk-pixbuf-2.0-0",
            "libpango-1.0-0", "libjpeg62-turbo", "libkrb5-3", "libcom-err2", "libproxy1v5",
            "libgcc-s1", "libpython3-stdlib", "zlib1g", "libldap2", "libssl3t64",
            f"libpython{sys.version_info.major}.{sys.version_info.minor}-stdlib"}
for listing in Path("/var/lib/dpkg/info").glob("*.list"):
    with listing.open(errors="replace") as files:
        if any(line.rstrip().rsplit("/", 1)[-1] in names and
               (".so" in line or line.endswith(".typelib\n")) for line in files):
            packages.add(listing.name.split(".list")[0].split(":")[0])
# Some minimal builders retain the notices but strip the package database.
if not Path("/var/lib/dpkg/info").is_dir():
    def normalized(name):
        return re.sub("[^a-z0-9]", "", name.lower().removesuffix("t64"))

    stems = {normalized(name.split(".so")[0]) for name in names if name.startswith("lib") and ".so" in name}
    for directory in Path("/usr/share/doc").iterdir():
        if any(normalized(directory.name).startswith(stem) and
               re.fullmatch(r"[0-9]*", normalized(directory.name)[len(stem):]) for stem in stems):
            packages.add(directory.name)
for name in sorted(packages):
    notice = Path("/usr/share/doc") / name / "copyright"
    if notice.is_file():
        shutil.copyfile(notice, dest / (name + ".txt"))
for name in ("LGPL-2", "LGPL-2.1", "GPL-2", "GPL-3", "Apache-2.0"):
    notice = Path("/usr/share/common-licenses") / name
    if notice.is_file():
        shutil.copyfile(notice, dest / (name + ".txt"))
dist = importlib.metadata.distribution("pyinstaller")
for entry in dist.files or []:
    if entry.name == "COPYING.txt":
        shutil.copyfile(dist.locate_file(entry), dest / "PyInstaller.txt")
        break
