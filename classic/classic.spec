# Build from the reviewed/generated staging tree, never from the old raw script.
import os
from pathlib import Path

src = Path(os.environ["CLASSIC_STAGE"])
a = Analysis(
    [str(src / "app.py")], pathex=[str(src)],
    datas=[("/usr/share/icons/hicolor/index.theme", "share/icons/hicolor")],
    hooksconfig={"gi": {
        "module-versions": {"Gtk": "3.0", "Gdk": "3.0"},
        "icons": ["Adwaita"], "themes": [], "languages": ["zh_CN", "en"],
    }},
    excludes=["tkinter", "gi.repository.Vte"],
)
pyz = PYZ(a.pure)
exe = EXE(pyz, a.scripts, [], exclude_binaries=True,
          name="steamos-toolbox", console=True, strip=False, upx=False)
bundle = COLLECT(exe, a.binaries, a.datas, name="SteamOS-Toolbox-Classic", strip=False, upx=False)
