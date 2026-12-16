"""The only child-process boundary in the Python application."""
import json
import os
from pathlib import Path
import subprocess
import sys

BINARY = Path(sys.executable if getattr(sys, "frozen", False) else __file__).resolve().with_name(
    "steamos-toolbox-classic"
)


def environment():
    env = os.environ.copy()
    if getattr(sys, "frozen", False):
        # Rust and its desktop children need the host's own library paths,
        # schemas and portals, not PyInstaller's GTK bundle.
        env.pop("LD_LIBRARY_PATH", None)
        original = env.pop("LD_LIBRARY_PATH_ORIG", None)
        if original:
            env["LD_LIBRARY_PATH"] = original
        for name in ("GI_TYPELIB_PATH", "GDK_PIXBUF_MODULE_FILE", "GTK_PATH", "GTK_EXE_PREFIX",
                     "GTK_DATA_PREFIX", "GSETTINGS_SCHEMA_DIR", "GIO_MODULE_DIR"):
            if sys._MEIPASS in env.get(name, ""):
                env.pop(name)
        data = [p for p in env.get("XDG_DATA_DIRS", "").split(":") if p and sys._MEIPASS not in p]
        if data:
            env["XDG_DATA_DIRS"] = ":".join(data)
        else:
            env.pop("XDG_DATA_DIRS", None)
    env["PATH"] = "/usr/bin:/bin:/usr/sbin:/sbin"
    return env


class Backend:
    def request(self, *args):
        result = subprocess.run(
            [str(BINARY), *args], env=environment(), stdin=subprocess.DEVNULL,
            capture_output=True, encoding="utf-8", errors="replace", check=False,
        )
        if result.returncode:
            raise RuntimeError(result.stderr.strip() or f"Backend: {result.returncode}")
        return result.stdout.strip()

    def read_json(self, *args):
        return json.loads(self.request(*args))


class PreviewBackend(Backend):
    """Local render checks only. Never dispatch apply, query a device or fetch real data."""
    def request(self, *args):
        if args[0] == "plan":
            return super().request(*args)
        if args[0] == "dual":
            return "true"
        if args[0] in ("apps", "libraries", "cache", "store", "search", "versions"):
            return "[]"
        raise AssertionError(args[0])
