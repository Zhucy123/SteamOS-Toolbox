"""Build the old GTK view from a pinned source. Never import or run the input file.

The ranges here are 1-based/inclusive; the SHA check is intentional. A new
revision must be reviewed before any line ranges or the digest are changed.
"""
import ast
import hashlib
from pathlib import Path
import sys
import urllib.request

REVISION = "2bc3e2d20f17ad4603fdf8f309124cd237a64639"
SHA256 = "396788b72f6ddd901a2196e3501d604f937d2b274b530cef4e6b91e71bd6b139"
URL = f"https://raw.githubusercontent.com/Zhucy123/steamdeck_toolbox/{REVISION}/steamdeck_gui.py"


def extract(data):
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise ValueError("Wrong classic GTK source. Expected steamdeck_toolbox@" + REVISION)
    lines = data.decode("utf-8").split("\n")

    def take(start, end):
        return "\n".join(lines[start - 1:end]) + "\n"

    # Theme data, icon bytes, i18n, changelog, categories, GTK helpers.
    parts = [
        take(1, 5), "gi.require_version('Gdk', '3.0')",
        take(43, 43), take(45, 48), take(51, 52), take(60, 60),
        take(63, 2033), take(2060, 4080), take(4119, 4457),
        # Frame of a task window, without the terminal or scripts.
        take(18066, 18097), take(18272, 18286),
        # Main GTK view, without sudo probes, scripts or external terminals.
        take(18557, 19933), take(19955, 20161), take(20257, 20345), take(20408, 20425),
        take(20470, 20493),
        # Original Flatpak catalog, cache chooser and version picker.
        take(20825, 20867), take(20888, 20894), take(21109, 21115),
        take(21122, 21137), take(21142, 21142),
        "        self.steamapps = self.backend.read_json('libraries')",
        take(21144, 21234), "        self.add_cache_options(box)", take(21235, 21356),
        take(21426, 21477), take(21495, 21500),
        'COMPAT_MIRRORS = [("GitHub（官方源）", "GitHub (official)", "")]',
        take(21632, 21664), take(21849, 21849),
        take(21856, 22156), take(22218, 22232),
        "            self._sync_buttons()", take(22233, 22235),
        take(22237, 22384), take(22758, 22791),
        # Keep flatpak selection/search/rendering, batch status and navigation.
        # There are no process, deletion or unfiltered .desktop writers here.
        take(22795, 22811), "        self.installed, self._fp_install_err = set(), ''",
        take(22813, 22836), "        self.add_scope(head)", take(22838, 22886),
        take(22905, 22942), take(22956, 23028), take(23055, 23059),
        "        err = self._fp_install_err", take(23061, 23226),
        take(23374, 23426), take(23429, 23457),
        "        self.add_scope(head)", take(23458, 23496),
        take(23515, 23541), take(23547, 23552), take(23567, 23605),
        "        rows, query_err = self.installed_rows, self.query_error",
        take(23619, 23687), take(23809, 23849), take(23854, 23857),
    ]
    result = "\n".join(parts)
    for before, after in (
        ('"steamdeck_toolbox", "config.json"', '"steamos-toolbox-classic", "config.json"'),
        ('self.quit_btn.connect("clicked", lambda b: self.destroy())',
         'self.quit_btn.connect("clicked", lambda b: self.close())'),
        ("<b>{title}", "<b>{GLib.markup_escape_text(title)}"),
        ('"input-gamepad-symbolic"', 'gamepad_icon()'),
        ("steamdeck_toolbox_error.log", "steamos-toolbox-classic.log"),
        ('t("term_embedded") if VTE_AVAILABLE else t("term_external")', '"GTK / Rust"'),
        ('("删除所选", "Delete selected")', '("继续", "Continue")'),
        ("所有版本都已安装。", "没有可安装的已验证版本。"),
        ("Every version is already installed.", "No verified versions available."),
        ("未检测到已安装的%s。", "未检测到由工具箱管理的%s。"),
        ("No installed %s found.", "No Toolbox-managed %s found."),
        # Unlike Chrome, the Chromium entry is an entirely separate product.
        ('["com.google.Chrome", "org.chromium.Chromium"]', '["com.google.Chrome"]'),
    ):
        if before not in result:
            raise ValueError("Expected GTK view text was not found: " + before)
        result = result.replace(before, after)
    result += """
def gamepad_icon():
    name = "input-gamepad-symbolic"
    return name if Gtk.IconTheme.get_default().has_icon(name) else "applications-games-symbolic"
"""
    tree = ast.parse(result)
    # Make a future accidentally expanded slice fail during the build.
    for node in ast.walk(tree):
        if isinstance(node, ast.Name) and node.id in {
            "subprocess", "Vte", "shutil", "BASH_SCRIPT", "BASH_SCRIPT_EN",
            "BASH_SCRIPT_ZH", "exec", "eval", "urllib", "launch_terminal",
        }:
            raise ValueError(f"Unexpected executable content at {node.lineno}: {node.id}")
        if isinstance(node, ast.Attribute) and node.attr in {
            "popen", "system", "kill", "killpg", "remove_tree", "unlink", "rmtree",
        }:
            raise ValueError(f"Unexpected operation at {node.lineno}: {node.attr}")
    return result


if __name__ == "__main__":
    if len(sys.argv) == 3:
        source = Path(sys.argv[2]).read_bytes()
    elif len(sys.argv) == 2:
        with urllib.request.urlopen(URL, timeout=45) as response:
            source = response.read(2_000_000)
    else:
        raise SystemExit("extract.py OUTPUT.py [EXACT_OLD_SOURCE.py]")
    Path(sys.argv[1]).write_text(extract(source), encoding="utf-8")
