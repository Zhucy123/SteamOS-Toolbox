"""SteamOS Toolbox · Classic, GTK 3 presentation with typed Rust jobs."""
import sys
import threading

import view as ui
from view import Gtk, GLib
from backend import Backend, PreviewBackend
from routes import catalogue, MANAGERS


def tr(zh, en):
    return en if ui.get_lang() == "en" else zh


def background(window, job, finish):
    """Never operate on widgets from a worker or after the window was destroyed."""
    def deliver(result, error):
        if not window.closed:
            finish(result, error)
        return False

    def run():
        try:
            result = job()
        except Exception as exc:
            GLib.idle_add(deliver, None, str(exc) or type(exc).__name__)
        else:
            GLib.idle_add(deliver, result, "")
    threading.Thread(target=run, daemon=True).start()


class Controller:
    def attach(self, parent):
        self.backend = parent.backend
        self.closed = False

    def guard(self):
        self.connect("destroy", lambda *_: setattr(self, "closed", True))

    def busy(self):
        return getattr(self, "phase", "") == "running"


class Task(Controller, ui.TaskWindow):
    def __init__(self, parent, key, name):
        self.attach(parent)
        super().__init__(parent, key, name)
        self.guard()
        self.connect("delete-event", lambda *_: self.busy())
        self.key = key
        self.options = catalogue(ui.get_lang() == "en")[key]
        self.pending = None
        self.epoch = 0
        self.phase = "ready"
        self.form = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        outer = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        outer.set_border_width(16)
        self.add(outer)
        outer.pack_start(self.form, False, False, 0)
        self.combo = Gtk.ComboBoxText()
        for option in self.options:
            self.combo.append_text(option.label)
        self.form.pack_start(self.combo, False, False, 0)
        self.fields = Gtk.Box(spacing=8)
        self.form.pack_start(self.fields, False, False, 0)
        self.log = Gtk.TextView(editable=False, cursor_visible=False, monospace=True)
        self.log.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
        for setter in (self.log.set_left_margin, self.log.set_right_margin,
                       self.log.set_top_margin, self.log.set_bottom_margin):
            setter(12)
        scroll = Gtk.ScrolledWindow()
        scroll.add(self.log)
        outer.pack_start(scroll, True, True, 0)
        buttons = Gtk.Box(spacing=10)
        outer.pack_start(buttons, False, False, 0)
        self.copy_button = Gtk.Button(label=tr("复制输出", "Copy output"))
        self.copy_button.connect("clicked", self.copy)
        buttons.pack_start(self.copy_button, False, False, 0)
        self.go = Gtk.Button()
        self.go.get_style_context().add_class("suggested-action")
        self.go.connect("clicked", self.advance)
        buttons.pack_end(self.go, False, False, 0)
        self.close_button = Gtk.Button(label=ui.t("close"))
        self.close_button.connect("clicked", lambda *_: self.destroy())
        buttons.pack_end(self.close_button, False, False, 0)
        self.combo.connect("changed", self.option_changed)
        self.combo.set_active(0)
        self.show_all()
        self.present()

    def copy(self, *_):
        buf = self.log.get_buffer()
        start, end = buf.get_bounds()
        Gtk.Clipboard.get(ui.Gdk.SELECTION_CLIPBOARD).set_text(buf.get_text(start, end, False), -1)

    def message(self, text, subtitle):
        self._task_header.props.subtitle = subtitle
        self.log.get_buffer().set_text(text)

    def option_changed(self, *_):
        for widget in self.fields.get_children():
            self.fields.remove(widget)
        option = self.options[self.combo.get_active()]
        self.current = option
        self.entry = None
        self.versions = None
        if option.field.startswith("store:"):
            self.versions = Gtk.ComboBoxText()
            self.fields.pack_start(self.versions, True, True, 0)
            self.versions.connect("changed", self.invalidate)
            reload_button = Gtk.Button(label=tr("读取官方版本", "Load versions"))
            reload_button.connect("clicked", self.load_versions)
            self.fields.pack_end(reload_button, False, False, 0)
        elif option.field:
            self.entry = Gtk.Entry()
            self.entry.set_placeholder_text(option.field)
            self.entry.connect("changed", self.invalidate)
            self.fields.pack_start(self.entry, True, True, 0)
            if option.field.endswith(("ZIP", ".zip")):
                choose = Gtk.Button(label=tr("选择文件", "Browse"))
                choose.connect("clicked", self.choose_file)
                self.fields.pack_end(choose, False, False, 0)
        self.fields.show_all()
        self.invalidate()

    def choose_file(self, *_):
        dialog = Gtk.FileChooserNative.new(self.current.field, self, Gtk.FileChooserAction.OPEN,
                                           ui.t("ok"), tr("取消", "Cancel"))
        if dialog.run() == Gtk.ResponseType.ACCEPT:
            self.entry.set_text(dialog.get_filename())
        dialog.destroy()

    def load_versions(self, *_):
        self.versions.remove_all()
        self.invalidate()
        epoch, name = self.epoch, self.current.field.split(":", 1)[1]
        self.message(name, tr("正在读取…", "Loading…"))

        def done(rows, error):
            if self.epoch != epoch:
                return
            if not rows:
                self.message(error or tr("官方商店暂无可验证的版本。", "No verifiable official versions."),
                             tr("无法取得版本", "Versions unavailable"))
                return
            for version in rows:
                self.versions.append_text(version)
            self.versions.set_active(0)
        background(self, lambda: self.backend.read_json("store", name), done)

    def args(self):
        value = self.entry.get_text() if self.entry is not None else ""
        if self.versions is not None:
            version = self.versions.get_active_text()
            if not version:
                raise ValueError(tr("请先读取并选择官方版本。", "Load and select an official version."))
            value = version + "#" + self.current.field.split(":", 1)[1]
        return self.current.args(value)

    def invalidate(self, *_):
        self.pending = None
        self.epoch += 1
        self.go.set_label(tr("检查", "Inspect") if self.current.inspect else tr("预览", "Preview"))
        self.go.set_sensitive(True)
        note = tr("检查不会修改系统。", "Read-only check.") if self.current.inspect else tr(
            "先预览操作，确认后才执行。若需要管理员授权，请只在系统弹窗中验证。",
            "Preview first. Changes require confirmation. Only authenticate in a system dialog.")
        self.message(self.current.label + "\n\n" + note, tr("准备就绪", "Ready"))

    def advance(self, *_):
        if self.busy():
            return
        try:
            scope, operation, target = self.args()
        except ValueError as exc:
            self.message(str(exc), tr("请检查输入", "Check input"))
            return
        change = (ui.get_lang(), scope, operation, target)
        apply = self.pending == change and not self.current.inspect
        if self.current.inspect:
            request = (operation, target) if target else (operation,)
        else:
            request = ("apply" if apply else "plan", *change)
        self.pending = None
        self.phase = "running"
        self.form.set_sensitive(False)
        self.go.set_sensitive(False)
        self.close_button.set_sensitive(False)
        self._task_header.props.subtitle = tr("执行中…", "Working…") if apply else tr("正在检查…", "Checking…")
        self.epoch += 1

        def finish(result, error):
            self.phase = "ready"
            self.form.set_sensitive(True)
            self.go.set_sensitive(True)
            self.close_button.set_sensitive(True)
            if error:
                self.invalidate()
                self.message(error, tr("未成功，可重新预览", "Failed; review and retry"))
            elif apply or self.current.inspect:
                self.invalidate()
                self.message(result or tr("操作已完成。", "Operation completed."),
                             tr("完成", "Finished"))
            else:
                self.pending = change
                self.message(result, tr("尚未执行 · 请确认", "Preview only · confirm to proceed"))
                self.go.set_label(tr("确认执行", "Confirm and run"))
        background(self, lambda: self.backend.request(*request), finish)


class Flatpak(Controller):
    installing = False

    def __init__(self, parent):
        self.attach(parent)
        self.scope = "user"
        self.query_error = ""
        self.installed_rows = []
        self.generation = 0
        self.loading = False
        super().__init__(parent)
        self.guard()
        self.connect("delete-event", self.on_close)

    def add_scope(self, head):
        self.selector = Gtk.ComboBoxText()
        self.selector.append("user", tr("当前用户", "User"))
        self.selector.append("system", tr("系统范围", "System"))
        self.selector.set_active(0)
        head.pack_start(self.selector, False, False, 0)
        self.selector.connect("changed", self.reload)

    def reload(self, *_):
        if self.busy():
            return
        self.scope = self.selector.get_active_id()
        if self.installing:
            self.picked = {}
        self._refresh_select_page()

    def _refresh_select_page(self):
        self.generation += 1
        self.loading = True
        generation, scope = self.generation, self.scope
        self.hint.set_text(tr("读取已安装应用…", "Reading apps…"))
        self.list_box.set_sensitive(False)
        self.main_btn.set_sensitive(False)
        if self.installing:
            self._search_gen += 1
            self.search_entry.set_sensitive(False)

        def done(rows, error):
            if generation != self.generation:
                return
            self.loading = False
            self.list_box.set_sensitive(True)
            if self.installing:
                self.installed = {r[0] for r in rows or []}
                self._fp_install_err = error
                self.search_entry.set_sensitive(not error)
            else:
                self.installed_rows = rows or []
                self.query_error = error
            super(Flatpak, self)._refresh_select_page()
            self._sync_buttons()
        background(self, lambda: self.backend.read_json("apps", scope), done)

    def _remote_search(self, query):
        try:
            return self.backend.read_json("search", self.scope, query), ""
        except Exception as exc:
            return [], str(exc)

    def _render_remote_rows(self, *args):
        if self.closed or self.busy():
            return False
        return super()._render_remote_rows(*args)

    def on_close(self, *_):
        if self.busy():
            self.cancelled = True
            self.detail_label.set_text(tr("当前应用完成后取消", "Stopping after this app"))
            return True
        return False

    def _on_main_clicked(self, *_):
        if self.loading:
            return
        if self.busy():
            self.on_close()
            return
        if self.phase != "select":
            self.selector.set_sensitive(True)
            self._back_to_select()
            return
        if self.installing:
            curated = {entry[1][0] for entry in ui.FLATPAK_CATALOG}
            self.queue = [("catalog-install" if row[0] in curated else "online-install", row[0])
                          for row in self._selected()]
        else:
            self.queue = [("uninstall", app_id) for app_id in self._selected()]
        if not self.queue:
            return
        self.selector.set_sensitive(False)
        if self.installing:
            self.search_entry.set_sensitive(False)
        self.queue_total = len(self.queue)
        self.done_count = self.fail_count = 0
        self.failed, self.error_lines = [], []
        self.cancelled = False
        self.phase = "running"
        self.stack.set_visible_child_name("progress")
        self._sync_buttons()
        self._next()

    def _next(self):
        n = self.done_count + self.fail_count
        self.prog_bar.set_fraction(n / self.queue_total)
        if self.cancelled or not self.queue:
            self._finish(bool(self.queue))
            return
        op, app_id = self.queue.pop(0)
        request = ("apply", ui.get_lang(), self.scope, op, app_id)
        self.prog_label.set_text(f"{n + 1}/{self.queue_total} · {app_id}")

        def done(_, error):
            if error:
                self.fail_count += 1
                self.error_lines.append(error)
                self.failed.append(app_id)
            else:
                self.done_count += 1
            self._next()
        background(self, lambda: self.backend.request(*request), done)


class FlatpakInstall(Flatpak, ui.FlatpakInstallWindow):
    installing = True


class FlatpakUninstall(Flatpak, ui.FlatpakUninstallWindow):
    pass


class Proton(Controller, ui.CompatManagerWindow):
    def __init__(self, parent):
        self.attach(parent)
        super().__init__(parent)
        self.guard()

    def _on_delete_event(self, *_):
        self.cancelled = True
        return self.busy()

    def _abort_download(self):
        self.cancelled = True
        self.detail_label.set_text(tr("当前操作完成后停止", "Stopping after current operation"))

    def _start_load(self):
        self.loading = True
        self.cancelled = False
        self._sync_buttons()
        self.hint.set_text(self._t("正在读取版本…", "Loading versions…"))
        family, action = self.family, self.action
        background(self, lambda: self.backend.read_json("versions", family, action),
                   lambda items, error: self._on_load_done(family, action, items or [], error))

    def _run_install(self, versions, _mirror):
        self._batch(versions, "install")

    def _run_uninstall(self, versions):
        self._batch(versions, "remove")

    def _batch(self, versions, verb):
        family = "cachy" if self.family == "cachyos" else self.family
        for n, tag in enumerate(versions):
            if self.cancelled:
                break
            GLib.idle_add(self.prog_label.set_text, f"{n + 1}/{len(versions)} · {tag}")
            try:
                self.backend.request("apply", ui.get_lang(), "user", family + "-" + verb, tag)
                self.batch_ok += 1
            except Exception as exc:
                self.failed_list.append((tag, str(exc)))
                self.batch_fail += 1
            GLib.idle_add(self.prog_bar.set_fraction, (n + 1) / len(versions))
        GLib.idle_add(self._finish_batch, len(versions))


class SteamCache(Controller, ui.CacheManagerWindow):
    def __init__(self, parent):
        self.attach(parent)
        super().__init__(parent)
        self.guard()

    def add_cache_options(self, box):
        self.restore = Gtk.CheckButton(label=tr("恢复之前移出的备份", "Restore previously parked data"))
        box.pack_start(self.restore, False, False, 0)

    def _on_delete_event(self, *_):
        self.cancelled = True
        return self.busy()

    def _update_items_hint(self):
        self.hint.set_text(tr("已选", "Selected") + f" {len(self.picked)} / {len(self.items)}")

    def _on_main_clicked(self, *_):
        if self.phase == "type":
            self.operation = ("shader" if self.cache_type == "shadercache" else "compat")
            self.operation += "-restore" if self.restore.get_active() else "-backup"
            self.scanning = True
            self._sync_buttons()
            self.stack.set_sensitive(False)
            background(self, lambda: self.backend.read_json("cache", self.operation), self.listed)
        elif self.phase == "items":
            info = tr("恢复到原目录，不覆盖新文件。", "Restore without overwriting new files.") \
                if self.restore.get_active() else tr(
                    "移动到同一游戏库中的备份，不释放空间。前缀可能包含存档，恢复前游戏将无法使用其中数据。",
                    "Park in this library, no space reclaimed. Saves inside a prefix are unavailable until restored.")
            self.confirm_label.set_text(info + "\n\n" + "\n".join(f"{r[1]} · {r[3]}" for r in self.picked))
            self.hint.set_text(tr("请先退出 Steam 和游戏。", "Exit Steam and games first."))
            self._set_phase("confirm", "confirm")
            self.main_btn.set_label(tr("确认执行", "Confirm"))
        elif self.phase == "confirm":
            self.pending = list(self.picked)
            self.cancelled = False
            self.errors = []
            self.processed = 0
            self._set_phase("running", "progress")
            self._next()
        elif self.busy():
            self.cancelled = True
            self.detail_label.set_text(tr("本项完成后停止", "Stopping after current item"))
        else:
            self._set_phase("type", "type")

    def listed(self, rows, error):
        self.scanning = False
        self.stack.set_sensitive(True)
        self._sync_buttons()
        if error or not rows:
            self.hint.set_text(error or tr("没有匹配的缓存。", "No matching cache entries."))
            return
        self.items, self.picked = rows, []
        self._populate_items()
        self._show_items_page()

    def _next(self):
        self.prog_bar.set_fraction(self.processed / len(self.picked))
        if self.cancelled or not self.pending:
            self._set_phase("done", "progress")
            self.prog_label.set_text(tr("已取消" if self.pending else "处理结束",
                                        "Cancelled" if self.pending else "Finished")
                                     + f" · {self.processed - len(self.errors)} / {len(self.picked)}")
            self.detail_label.set_text("\n".join(self.errors[:3]))
            return
        _, name, _, target = self.pending.pop(0)
        self.prog_label.set_text(name or target)

        def done(_, error):
            self.processed += 1
            if error:
                self.errors.append(f"{target}: {error}")
            self._next()
        background(self, lambda: self.backend.request("apply", ui.get_lang(), "user",
                                                      self.operation, target), done)


WINDOWS = {cls.__name__: cls for cls in (FlatpakInstall, FlatpakUninstall, Proton, SteamCache)}


class Main(ui.MainWindow):
    def __init__(self, backend):
        self.backend = backend
        self.windows = {}
        super().__init__()
        self.connect("delete-event", self.on_close)

    def _settings_hover_preview(self, name, func_key):
        # Do not promise the legacy shell's unrestricted operations in this layout.
        choices = catalogue(ui.get_lang() == "en").get(func_key)
        if func_key == "steamdeck_cache_manager":
            body = tr("按游戏移出或恢复缓存和前缀，不直接删除存档。",
                      "Park or restore per-game caches and prefixes without deleting saves.")
        elif choices and (len(choices) > 1 or choices[0].label != tr("操作预览", "Review")):
            body = "\n".join("• " + c.label for c in choices)
        else:
            body = ui.func_desc(func_key) or name
        self._settings_detail_show(name, body)
        return False

    def detect_system_type(self):
        return "双系统" if self.backend.read_json("dual") else "单系统"

    def run_function(self, func_name, func_key):
        existing = self.windows.get(func_key)
        if existing is not None:
            existing.present()
            return existing
        if func_key in MANAGERS:
            window = WINDOWS[MANAGERS[func_key]](self)
        else:
            window = Task(self, func_key, func_name)
        self.windows[func_key] = window
        window.connect("destroy", lambda *_: self.windows.pop(func_key, None))
        return window

    def on_close(self, *_):
        for window in self.windows.values():
            if window.busy():
                window.present()
                return True
        for window in list(self.windows.values()):
            window.destroy()
        return False


def show(backend):
    ui.set_lang(ui.load_lang_pref())
    ui.apply_app_css(ui.load_theme_pref())
    window = Main(backend)
    window.show_all()
    window._apply_theme_layout(ui.load_theme_pref())
    window.check_resize()
    window._restore_adaptive_size(only_if_smaller=False)
    window.present()
    window.open_category("support")
    return window


def self_test():
    fixture = PreviewBackend()
    if not fixture.request("plan", "zh", "user", "update", ""):
        raise RuntimeError("Missing Rust preview")
    window = show(fixture)
    for key, *_ in ui.category_meta():
        window.open_category(key)
    keys = set(window.func_map.values())
    if keys != set(catalogue()) | set(MANAGERS):
        raise RuntimeError("Incomplete classic routing")
    for key in sorted(keys):
        child = window.run_function(ui.fl(key), key)
        if not child.get_visible() or child.get_transient_for() != window:
            raise RuntimeError("Missing child window: " + key)
        child.destroy()
    window.destroy()
    print(f"GTK 3: {len(keys)} windows, {len(ui.category_meta())} categories, {len(ui.THEME_MODES)} themes")


if __name__ == "__main__":
    GLib.set_prgname("steamos-toolbox-classic")
    if sys.argv[1:] == ["--self-test"]:
        self_test()
    elif sys.argv[1:]:
        raise SystemExit("Usage: steamos-toolbox [--self-test]")
    else:
        ui.install_excepthook()
        main = show(Backend())
        main.connect("destroy", Gtk.main_quit)
        Gtk.main()
