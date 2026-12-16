"""Run in a fresh Xvfb display; all mutating requests use an in-memory fixture."""
import json
import sys
import time
import unittest

import app
from app import Gtk, ui
from backend import PreviewBackend
from routes import MANAGERS, catalogue

ERRORS = []


def trap(*info):
    ERRORS.append(info[1])
    sys.__excepthook__(*info)


def settle(predicate, seconds=8):
    stop = time.monotonic() + seconds
    while time.monotonic() < stop:
        while Gtk.events_pending():
            Gtk.main_iteration()
        if ERRORS:
            raise ERRORS.pop(0)
        if predicate():
            return
        time.sleep(0.004)
    raise AssertionError("GTK did not reach the expected state")


def sample(choice):
    if choice.field.startswith("store:"):
        return "20@1.0#" + choice.field.split(":", 1)[1]
    if choice.field.startswith("GPT-"):
        return "204AEF8D-91EF-436E-8DCE-52AD01811A50|21436587ABCDEF01"
    if choice.field.startswith("clover-release"):
        return "clover-release-123456"
    if choice.operation == "order":
        return "/esp"
    if choice.field == "ZIP":
        return "/unused/fixture.zip"
    if choice.field.endswith(".zip"):
        return "/unused/" + choice.field
    return "21436587ABCDEF01" if choice.field else ""


class Fixture(PreviewBackend):
    def __init__(self, dual=True):
        self.dual = dual
        self.requests = []
        self.fail = False

    def request(self, *args):
        self.requests.append(args)
        if args[0] == "dual":
            return json.dumps(self.dual)
        if args[0] == "apps":
            return json.dumps([["org.demo.Installed", "Example"]])
        if args[0] == "search":
            return json.dumps([["org.demo.Search", "Remote"]])
        if args[0] == "libraries":
            return json.dumps(["/unused/steamapps"])
        if args[0] == "cache":
            return json.dumps([["12", "Demo", 25, "12@/unused/steamapps"]])
        if args[0] == "store":
            return json.dumps(["20@1.0"])
        if args[0] == "versions":
            return json.dumps([{"ge": "GE-Proton11-17", "cachyos": "cachyos-11.0-20261015-slr",
                                "dw": "dwproton-11.0-18"}[args[1]]])
        if args[0] in ("order", "watt-anchor"):
            return "read only"
        if args[0] == "plan":
            return "preview"
        if args[0] == "apply":
            if self.fail:
                raise RuntimeError("cancelled by test")
            return "fixture"
        raise AssertionError(args)

    @property
    def applied(self):
        return [request for request in self.requests if request[0] == "apply"]


class Classic(unittest.TestCase):
    def setUp(self):
        self.backend = Fixture()
        self.main = app.show(self.backend)
        self.main.on_lang_row_clicked(None, "zh")
        self.main.on_theme_row_clicked(None, "dark")

    def tearDown(self):
        for win in list(self.main.windows.values()):
            win.destroy()
        self.main.destroy()
        settle(lambda: True)

    def open(self, key):
        window = self.main.run_function(ui.fl(key), key)
        self.assertIs(window, self.main.run_function(ui.fl(key), key))
        self.assertTrue(window.get_visible())
        self.assertEqual(window.get_transient_for(), self.main)
        return window

    def test_real_rust_plans_only(self):
        # Calling the actual packaged binary is restricted to previews here.
        preview = PreviewBackend()
        n = 0
        for language in ("zh", "en"):
            for key, choices in catalogue(language == "en").items():
                for choice in choices:
                    if choice.inspect:
                        continue
                    request = choice.args(sample(choice))
                    with self.subTest(key=key, request=request):
                        self.assertTrue(preview.request("plan", language, *request))
                        n += 1
        print(f"Rust: {n} localized plans")
        self.assertEqual(n, 194)
        with self.assertRaises(AssertionError):
            preview.request("apply", "zh", "user", "update", "")

    def test_themes_languages_and_routes(self):
        expected = set(catalogue()) | set(MANAGERS)
        cats = [item[0] for item in ui.category_meta()]
        self.assertEqual(cats, ["support", "changelog", "sysopt", "plugins",
                                "software", "network", "update"])
        self.assertEqual(len(expected), 42)
        self.assertEqual(len(ui.THEME_MODES), 13)
        for lang in ("en", "zh"):
            self.main.on_lang_row_clicked(None, lang)
            self.assertEqual(ui.get_lang(), lang)
            for mode in ui.THEME_MODES:
                self.main.on_theme_row_clicked(None, mode)
                self.assertEqual(ui.load_theme_pref(), mode)
                for cat in cats:
                    self.main.open_category(cat)
                    self.assertEqual(self.main._current_cat_id, cat)
                self.assertEqual(set(self.main.func_map.values()), expected)
                if lang == "en":
                    self.assertEqual(self.main.category_title.get_text(), "Update & Uninstall")
        self.assertEqual(len(ui.FLATPAK_CATALOG), 37)
        self.assertTrue(all(ui.load_icon_pixbuf(name, 28) for name in ui.EMBEDDED_ICONS))
        self.assertFalse(self.backend.applied)

    def test_search_and_dual_boot(self):
        self.main.search_entry.set_text("Clover")
        self.main.on_search_changed(self.main.search_entry)
        self.assertTrue(len(self.main.search_store))
        self.main.search_list_box.get_children()[0].clicked()
        self.assertIn("clover_install_or_reinstall", self.main.windows)
        single = app.show(Fixture(dual=False))
        single.open_category("sysopt")
        self.assertEqual(len(single.func_map), 40)
        self.assertNotIn("fix_boot", single.func_map.values())
        single.destroy()

    def test_all_task_buttons_and_confirmation(self):
        for key, choices in catalogue().items():
            window = self.open(key)
            for index, choice in enumerate(choices):
                window.combo.set_active(index)
                before = len(self.backend.applied)
                if window.versions is not None:
                    window.load_versions()
                    settle(lambda: window.versions.get_active() >= 0)
                elif window.entry is not None:
                    window.entry.set_text(sample(choice))
                window.go.clicked()
                settle(lambda: not window.busy())
                self.assertEqual(len(self.backend.applied), before)
                if not choice.inspect:
                    self.assertIsNotNone(window.pending, key)
                    window.go.clicked()
                    settle(lambda: not window.busy())
                    self.assertEqual(self.backend.applied[-1], ("apply", "zh", *choice.args(sample(choice))))
                    self.assertIsNone(window.pending)
            window.destroy()
        self.assertEqual(len(self.backend.applied), 97)

    def test_changed_choice_and_failed_authorization(self):
        win = self.open("clear_hosts_cache")
        win.go.clicked()
        settle(lambda: win.pending)
        win.combo.set_active(1)
        self.assertIsNone(win.pending)
        win.go.clicked()
        settle(lambda: win.pending)
        self.assertFalse(self.backend.applied)
        self.backend.fail = True
        win.go.clicked()
        settle(lambda: not win.busy())
        self.assertIsNone(win.pending)
        self.assertTrue(win.go.get_sensitive())
        self.assertIn("cancelled by test", win.log.get_buffer().props.text)
        self.assertEqual(self.backend.applied[-1], ("apply", "zh", "system", "classic-setting", "hosts-clean"))

    def test_flatpak_selection_and_scope(self):
        win = self.open("install_flatpak_apps_gui")
        settle(lambda: len(win._walk_checkbuttons()) > 1)
        cb = win._walk_checkbuttons()[0]
        cb.set_active(True)
        win.search_entry.set_text("fixture")
        win._on_search_changed(win.search_entry)
        settle(lambda: len(win._walk_checkbuttons()) == 1)
        win._walk_checkbuttons()[0].set_active(True)
        self.assertEqual(len(win._selected()), 2)
        win.main_btn.clicked()
        settle(lambda: win.phase == "done")
        self.assertEqual(win.done_count, 2)
        self.assertEqual([args[3] for args in self.backend.applied], ["catalog-install", "online-install"])
        win = self.open("uninstall_other_flatpak_apps")
        win.selector.set_active_id("system")
        settle(lambda: bool(win._walk_checkbuttons()) and win.list_box.get_sensitive())
        win._walk_checkbuttons()[0].set_active(True)
        win.main_btn.clicked()
        settle(lambda: win.phase == "done")
        self.assertEqual(self.backend.applied[-1], ("apply", "zh", "system", "uninstall", "org.demo.Installed"))

    def test_shader_and_prefix_transactions(self):
        win = self.open("steamdeck_cache_manager")
        for group in ("shader", "compat"):
            for op in ("backup", "restore"):
                win.rb_compat.set_active(group == "compat")
                win.restore.set_active(op == "restore")
                win.main_btn.clicked()
                settle(lambda: win.phase == "items")
                win._walk_checkbuttons()[0].set_active(True)
                win.main_btn.clicked()
                self.assertEqual(win.phase, "confirm")
                win.main_btn.clicked()
                settle(lambda: win.phase == "done")
                self.assertEqual(self.backend.applied[-1][3:], (group + "-" + op, "12@/unused/steamapps"))
                win.main_btn.clicked()

    def test_six_proton_operations(self):
        win = self.open("ge_proton_manager")
        for rb, family, op in win._op_radios:
            rb.set_active(True)
            win.main_btn.clicked()
            settle(lambda: win.phase == "list")
            win._walk_checkbuttons()[0].set_active(True)
            win.main_btn.clicked()
            self.assertEqual(win.phase, "confirm")
            win.main_btn.clicked()
            settle(lambda: win.phase == "done")
            verb = "install" if op == "install" else "remove"
            self.assertEqual(self.backend.applied[-1][3],
                             ("cachy" if family == "cachyos" else family) + "-" + verb)
            win.main_btn.clicked()


if __name__ == "__main__":
    sys.excepthook = trap
    unittest.main(verbosity=2)
