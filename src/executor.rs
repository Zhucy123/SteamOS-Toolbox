//! Confirmation, cancellation, and completion run on the GUI thread.
//! Only the immutable confirmed action crosses into the worker.
use super::{Toolbox, View, clover_target_available, refresh::Refresh};
use slint::ComponentHandle;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64},
};
use steamdeck_toolbox::{actions::Action, clover, flatpak, system};

fn preview_text(app: &Toolbox, action: &Action, english: bool) -> String {
    use slint::Model;
    let (rows, system) = match action {
        Action::CatalogInstall(..) => (app.get_catalog_rows(), None),
        Action::Uninstall(scope, _) | Action::FlatpakLaunch(scope, _) => (
            app.get_installed_rows(),
            Some(matches!(scope, flatpak::Scope::System)),
        ),
        _ => return action.plan(english),
    };
    action.plan_with_labels(english, |id| {
        rows.iter()
            .find(|r| r.id.as_str() == id && system.is_none_or(|s| s == r.system))
            .map(|r| {
                if english {
                    r.name_en.to_string()
                } else {
                    r.name_zh.to_string()
                }
            })
    })
}

pub(super) fn bind(app: &Toolbox, refresh: Refresh, search_epoch: Arc<AtomicU64>) {
    let started = std::rc::Rc::new(std::cell::Cell::new(std::time::Instant::now()));
    let clock = started.clone();
    app.on_task_seconds(move || clock.get().elapsed().as_secs().min(i32::MAX as u64) as i32);
    let pending = std::rc::Rc::new(std::cell::RefCell::new(None::<(Action, String, bool)>));
    let cancel = Arc::new(AtomicBool::new(false));
    let weak = app.as_weak();
    let request = pending.clone();
    let preview_refresh = refresh.clone();
    app.on_preview(move |operation, system, target| {
        let Some(app) = weak.upgrade() else { return };
        if app.get_busy() || app.get_confirming() || app.get_inventory_pending() {
            return;
        }
        app.set_task_result(false);
        app.set_short_notice(false);
        let op = operation.as_str();
        let purge = matches!(op, "compat-purge" | "shader-purge");
        app.set_purge_preview(purge);
        if matches!(op, "clover-settings-apply" | "clover-settings-rollback")
            && !clover_target_available(app.get_page(), &app.get_clover_mounts(), &target)
        {
            return;
        }
        if matches!(
            op,
            "clover-vendor-install-new" | "clover-vendor-install-park"
        ) && (system
            || !clover_target_available(app.get_page(), &app.get_clover_vendor_mounts(), &target))
        {
            return;
        }
        let scope = if system {
            flatpak::Scope::System
        } else {
            flatpak::Scope::User
        };
        match Action::parse(op, scope, target.as_str()) {
            Ok(action) if !action.allowed_on(system::BuildArchitecture::current()) => {
                app.set_notice_zh("此构建架构暂不支持该操作，未作改动。".into());
                app.set_notice_en(
                    "This action is unavailable on this build architecture. No changes made."
                        .into(),
                );
                app.set_confirming(false);
                request.borrow_mut().take();
            }
            Ok(action) => {
                app.set_blocked(false);
                if matches!(
                    View::from_index(app.get_page()),
                    View::Library | View::Recovery
                ) && let Action::SteamCache(cache) = &action
                {
                    let cache = cache.clone();
                    preview_refresh.invalidate();
                    app.set_busy(true);
                    app.set_confirming(true);
                    app.set_notice_zh("正在检查 Steam、游戏库和目标目录……".into());
                    app.set_notice_en("Checking Steam, the library and destination…".into());
                    let weak = weak.clone();
                    std::thread::spawn(move || {
                        let result = if purge {
                            cache.preview_purge().map(|path| (path, None))
                        } else {
                            cache.preview_move().map(|(from, to)| (from, Some(to)))
                        };
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            app.set_busy(false);
                            match result {
                                Ok((source, None)) => {
                                    app.set_notice_zh(
                                        format!("{}\n\n将永久删除的备份\n{}", cache.describe(false), source.display()).into(),
                                    );
                                    app.set_notice_en(
                                        format!("{}\n\nBackup to delete permanently\n{}", cache.describe(true), source.display()).into(),
                                    );
                                }
                                Ok((source, Some(destination))) => {
                                    app.set_notice_zh(
                                        format!(
                                            "{}\n\n来源目录\n{}\n\n目标目录\n{}",
                                            cache.describe(false),
                                            source.display(),
                                            destination.display()
                                        )
                                        .into(),
                                    );
                                    app.set_notice_en(
                                        format!(
                                            "{}\n\nFrom\n{}\n\nTo\n{}",
                                            cache.describe(true),
                                            source.display(),
                                            destination.display()
                                        )
                                        .into(),
                                    );
                                }
                                Err(error) => {
                                    app.set_blocked(true);
                                    let reason =
                                        if error.kind() == std::io::ErrorKind::AlreadyExists {
                                            "目标已存在。请先核对现有数据，工具箱不会覆盖它。"
                                        } else if error.kind() == std::io::ErrorKind::ResourceBusy {
                                            "请先确认 Steam 和游戏已退出，再重新预览。"
                                        } else if purge {
                                            "无法验证备份。请刷新列表，只有工具箱创建且身份可核实的备份才能永久删除。"
                                        } else {
                                            "无法核实游戏库或备份。请返回列表并刷新。"
                                        };
                                    app.set_notice_zh(format!("{reason}\n\n{error}").into());
                                    app.set_notice_en(format!("Cannot continue. {error}").into());
                                }
                            }
                        });
                    });
                    *request.borrow_mut() = Some((action, op.to_owned(), system));
                    return;
                }
                app.set_notice_zh(preview_text(&app, &action,false).into());
                app.set_notice_en(preview_text(&app, &action,true).into());
                app.set_confirming(true);
                *request.borrow_mut() = Some((action, op.to_owned(), system));
            }
            Err(e) => {
                app.set_notice_zh(format!("操作或目标无效：{e}").into());
                app.set_notice_en(e.into());
                app.set_confirming(false);
            }
        }
    });
    let weak = app.as_weak();
    let request = pending.clone();
    app.on_reject(move || {
        if let Some(app) = weak.upgrade()
            && !app.get_busy()
        {
            request.borrow_mut().take();
            app.set_blocked(false);
            app.set_confirming(false);
            app.set_short_notice(true);
            app.set_notice_zh("已取消，未改动。".into());
            app.set_notice_en("Cancelled. No changes made.".into());
        }
    });
    let flag = cancel.clone();
    let weak = app.as_weak();
    app.on_cancel_operation(move || {
        if let Some(app) = weak.upgrade()
            && app.get_cancellable()
        {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
            app.set_stopping(true);
            app.set_cancellable(false);
            app.set_notice_zh("已请求取消，正在等待操作停止并核对结果。".into());
            app.set_notice_en(
                "Cancellation requested. Waiting for the operation to finish.".into(),
            );
        }
    });
    let weak = app.as_weak();
    app.on_confirm(move || {
        let Some(app) = weak.upgrade() else { return };
        if app.get_busy() || app.get_blocked() || !app.get_confirming() {
            return;
        }
        let Some((action, op, system)) = pending.borrow_mut().take() else {
            return;
        };
        app.set_confirming(false);
        search_epoch.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        app.set_online_state(0);
        app.set_busy(true);
        let start = std::time::Instant::now();
        started.set(start);
        app.set_task_title_zh(super::menus::title(&op, false).into());
        app.set_task_title_en(super::menus::title(&op, true).into());
        app.set_stopping(false);
        app.set_operation_running(true);
        app.set_cancellable(action.can_cancel());
        app.set_notice_zh("正在执行，请勿关闭工具箱。".into());
        app.set_notice_en("Working. Keep the Toolbox open.".into());
        cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        let (weak, cancel) = (weak.clone(), cancel.clone());
        let refresh = refresh.clone();
        refresh.invalidate();
        std::thread::spawn(move || {
            let drafted = matches!(&action, Action::Clover(clover::Request::Settings(_)));
            let result = action.execute(&cancel);
            let elapsed = start.elapsed();
            let requested = cancel.load(std::sync::atomic::Ordering::Relaxed);
            let issue = result
                .as_ref()
                .err()
                .map(|e| super::history::Issue::classify(e, requested));
            let restore = super::history::destination(&op, result.is_ok()) == 10;
            let saved = super::history::record(
                op,
                system,
                result.is_ok(),
                requested,
                elapsed.as_millis() as u64,
                issue,
            )
            .is_ok();
            let _ = weak.upgrade_in_event_loop(move |app| {
                app.set_offer_restore(restore);
                finish(&app, drafted, result, elapsed, requested, issue);
                if !saved {
                    app.set_short_notice(false);
                    app.set_notice_zh(
                        format!("{}\n未能保存任务历史。", app.get_notice_zh()).into(),
                    );
                    app.set_notice_en(
                        format!("{}\nCould not save history.", app.get_notice_en()).into(),
                    );
                }
                // The store lists upstream versions, not local installation state.
                if !matches!(View::from_index(app.get_page()), View::DeckyStore) {
                    refresh.start(&app);
                }
            });
        });
    });
    let weak = app.as_weak();
    app.window().on_close_requested(move || {
        if weak
            .upgrade()
            .is_some_and(|app| app.get_operation_running())
        {
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            // This process owns one window. Let ComponentHandle::run hide it
            // after the event loop stops. Hiding it inside an input callback
            // can race KWin removing its X11 parent while winit queries it.
            match slint::quit_event_loop() {
                Ok(()) => slint::CloseRequestResponse::KeepWindowShown,
                Err(_) => slint::CloseRequestResponse::HideWindow,
            }
        }
    });
}

pub(super) fn finish(
    app: &Toolbox,
    drafted: bool,
    result: Result<Option<String>, String>,
    elapsed: std::time::Duration,
    requested: bool,
    issue: Option<super::history::Issue>,
) {
    if drafted
        && let Ok(Some(ref path)) = result
        && let Some(name) = std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
    {
        app.set_clover_draft_id(name.into());
    }
    app.set_task_result(true);
    app.set_short_notice(matches!(result, Ok(None)) && !requested);
    let duration = elapsed.as_secs_f64();
    let title_zh = app.get_task_title_zh();
    let title_en = app.get_task_title_en();
    let (zh, en) = match result {
        Ok(detail) => {
            let text = detail.map(|s| format!("\n{s}")).unwrap_or_default();
            let (zh, en) = if requested {
                (
                    "已请求取消，任务仍已完成",
                    "Completed despite cancellation request",
                )
            } else {
                ("已完成", "Done")
            };
            (
                format!("{zh} · {title_zh} · {duration:.1} 秒{text}"),
                format!("{en} · {title_en} · {duration:.1} s{text}"),
            )
        }
        Err(detail) => {
            let (zh, en) = issue.unwrap_or(super::history::Issue::Other).hint();
            let (state, status) = if requested {
                ("未完成 · 已请求取消", "Not completed · Cancel requested")
            } else {
                ("未完成", "Not completed")
            };
            (
                format!("{state} · {title_zh} · {duration:.1} 秒\n{zh}\n{detail}"),
                format!("{status} · {title_en} · {duration:.1} s\n{en}\n{detail}"),
            )
        }
    };
    app.set_notice_zh(zh.into());
    app.set_notice_en(en.into());
    app.set_cancellable(false);
    app.set_operation_running(false);
    app.set_busy(false);
}
