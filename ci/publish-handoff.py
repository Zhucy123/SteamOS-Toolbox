"""Publish one local, unsigned handoff with no overwrite, even on a race."""
import ctypes
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile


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
            for name in (archive, "release.manifest", "build-info.txt", "SHA256SUMS"):
                with (work / name).open("rb") as src, (Path(scratch) / name).open("xb") as out:
                    os.fchmod(out.fileno(), 0o600)
                    shutil.copyfileobj(src, out)
                    out.flush()
                    os.fsync(out.fileno())
            with os.scandir(scratch) as items:
                if len(list(items)) != 4:
                    raise ValueError("Unexpected handoff contents")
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
