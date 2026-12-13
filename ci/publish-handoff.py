"""Publish one local, unsigned handoff with no overwrite, even on a race."""
import ctypes
import hashlib
import os
from pathlib import Path
import re
import stat
import sys
import tempfile


REQUIRED = {"lint", "no-default-tests", "release-tests", "decky-user-state",
            "glibc-ceiling", "handoff-evidence-test", "signed-offline", "signed-https"}
OPTIONAL = {"swap-image", "ntfs-windows-mock", "wayland-session",
            "zram-component", "decky-unit", "decky-system-files", "asklink-archive", "clover-archive", "zram-generator",
            "esp-image", "ntfs-image", "jammy-cli", "jammy-gui-libs", "x11-windows", "x11-resolutions"}
OUT_OF_SCOPE = {"arm64-native", "steamos-hardware", "project-signature"}
META_LIMIT = 128 * 1024
ARCHIVE_LIMIT = 256 * 1024 * 1024


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(65536), b""):
            digest.update(block)
    return digest.hexdigest()


def check_evidence(folder, archive, names):
    hashes = {}
    for line in (folder / "SHA256SUMS").read_text(encoding="ascii").splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9._-]+)", line)
        if not match or match[2] in hashes:
            raise ValueError("Invalid or duplicate handoff checksum")
        hashes[match[2]] = match[1]
    if set(hashes) != set(names) - {"SHA256SUMS"}:
        raise ValueError("Checksums must list all and only the handoff content files")
    for name, digest in hashes.items():
        if sha256(folder / name) != digest:
            raise ValueError(f"Handoff digest mismatch: {name}")

    info = (folder / "build-info.txt").read_text(encoding="utf-8")
    trees = re.findall(r"^git_tree=([0-9a-f]{40})$", info, re.MULTILINE)
    if len(trees) != 1:
        raise ValueError("Missing or ambiguous Git tree identity")
    header = [f"git_tree\t{trees[0]}", f"archive\t{archive}",
              f"archive_sha256\t{hashes[archive]}", "check\tresult\tdetail"]
    rows = (folder / "verification.tsv").read_text(encoding="utf-8").splitlines()
    if rows[:4] != header:
        raise ValueError("Verification record does not identify this archive and Git tree")
    checks = {}
    for row in rows[4:]:
        fields = row.split("\t")
        if len(fields) != 3 or fields[0] in checks or not fields[2].strip():
            raise ValueError("Incomplete or duplicate verification row")
        checks[fields[0]] = fields[1]
    if set(checks) != REQUIRED | OPTIONAL | OUT_OF_SCOPE:
        raise ValueError("Verification record has missing or unknown checks")
    if (any(checks[key] != "PASS" for key in REQUIRED)
            or any(checks[key] not in ("PASS", "SKIPPED") for key in OPTIONAL)
            or any(checks[key] != "NOT_TESTED" for key in OUT_OF_SCOPE)
            or (checks["jammy-gui-libs"] == "PASS" and checks["jammy-cli"] != "PASS")):
        raise ValueError("Verification record claims impossible or incomplete coverage")


def publish(work, archive, destination):
    if not re.fullmatch(r"steamos-toolbox-\d+\.\d+\.\d+-beta\.\d+-linux-x86_64\.tar\.gz", archive):
        raise ValueError("Unexpected archive name")
    parent = destination.parent
    if not destination.name or destination.name == ".." or parent.resolve(strict=True) != parent:
        raise ValueError("Use an absolute, canonical parent directory")
    fd = os.open(parent, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        meta = os.fstat(fd)
        if meta.st_uid != os.geteuid() or meta.st_mode & 0o022 or os.geteuid() == 0:
            raise ValueError("Choose a user-owned parent without group or other write access")
        with tempfile.TemporaryDirectory(dir=f"/proc/self/fd/{fd}") as scratch:
            names = (archive, "release.manifest", "build-info.txt", "verification.tsv", "SHA256SUMS")
            folder = Path(scratch)
            for name in names:
                src_fd = os.open(work / name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
                with os.fdopen(src_fd, "rb") as src, (folder / name).open("xb") as out:
                    source = os.fstat(src.fileno())
                    limit = ARCHIVE_LIMIT if name == archive else META_LIMIT
                    if not stat.S_ISREG(source.st_mode) or not 0 < source.st_size <= limit:
                        raise ValueError(f"Handoff input is not a bounded regular file: {name}")
                    os.fchmod(out.fileno(), 0o600)
                    total = 0
                    while block := src.read(65536):
                        total += len(block)
                        if total > limit:
                            raise ValueError(f"Handoff input exceeds its limit: {name}")
                        out.write(block)
                    out.flush()
                    os.fsync(out.fileno())
            check_evidence(folder, archive, names)
            dir_fd = os.open(scratch, os.O_RDONLY | os.O_DIRECTORY)
            try:
                os.fsync(dir_fd)
            finally:
                os.close(dir_fd)
            rename = ctypes.CDLL(None, use_errno=True).renameat2
            rename.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
            if rename(fd, os.fsencode(Path(scratch).name), fd, os.fsencode(destination.name), 1):
                error = ctypes.get_errno()
                raise OSError(error, os.strerror(error), destination)
            os.fsync(fd)
    finally:
        os.close(fd)


if __name__ == "__main__":
    publish(Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3]))
