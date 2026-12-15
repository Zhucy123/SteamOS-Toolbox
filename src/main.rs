#[cfg(feature = "gui")]
mod admin_desktop;
#[cfg(feature = "gui")]
mod desktop;
#[cfg(feature = "gui")]
mod display;
#[cfg(feature = "gui")]
mod history;

use std::sync::atomic::AtomicBool;
use std::{env, process::ExitCode};
use steamdeck_toolbox::{actions::Action, clover, decky_retirement, decky_status, flatpak, system};

#[cfg(feature = "gui")]
use steamdeck_toolbox::device_tools;
mod report;
use report::{View, report};
#[cfg(feature = "gui")]
mod executor;
#[cfg(feature = "gui")]
mod menus;
#[cfg(feature = "gui")]
mod refresh;

#[cfg(feature = "gui")]
slint::include_modules!();

#[cfg(feature = "gui")]
fn clover_target_available(
    page: i32,
    mounts: &slint::ModelRc<slint::SharedString>,
    target: &str,
) -> bool {
    page == 7
        && target.starts_with('/')
        && target
            .split_once('|')
            .is_some_and(|(mount, _)| slint::Model::iter(mounts).any(|path| path.as_str() == mount))
}

#[cfg(feature = "gui")]
fn apply_theme(app: &Toolbox, theme: steamdeck_toolbox::preferences::Theme) {
    let style = theme.style();
    let color =
        |rgb: u32| slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
    app.set_theme_colors(ThemeColors {
        background: color(style.background),
        title: color(style.title),
        muted: color(style.muted),
        accent: color(style.accent),
        dark_controls: style.dark_controls,
    });
}

#[cfg(feature = "gui")]
fn apply_preferences(app: &Toolbox, prefs: steamdeck_toolbox::preferences::Preferences) {
    app.set_english(prefs.language.english());
    app.set_language_index(prefs.language.index());
    app.set_theme_index(prefs.theme.index());
    apply_theme(app, prefs.theme);
}

#[cfg(feature = "gui")]
fn gui(clover_only: bool) -> Result<(), slint::PlatformError> {
    use slint::ComponentHandle;
    let app = menus::create()?;
    slint::set_xdg_app_id(steamdeck_toolbox::shortcuts::app_id(clover_only))?;
    display::adapt(&app);
    app.set_clover_only(clover_only);
    app.on_valid_plugin_folder(|name| steamdeck_toolbox::decky::folder_name(&name));
    app.set_product_version(env!("CARGO_PKG_VERSION").into());
    let host = system::inspect();
    app.set_host_description(
        format!(
            "{}  ·  {}  ·  {}",
            host.display_name(),
            host.version.as_deref().unwrap_or("Linux"),
            env::consts::ARCH
        )
        .into(),
    );
    app.set_steam_deck(host.family == system::DeviceFamily::SteamDeck);
    let platform_tools = system::BuildArchitecture::current().allows_platform_tools();
    app.set_limited_architecture(!platform_tools);
    app.set_decky_service_supported(
        platform_tools
            && host.host_os == system::HostOs::SteamOs
            && unsafe { libc::geteuid() } != 0,
    );
    app.set_calibrate_sticks(device_tools::Calibration::Thumbsticks.available_on(&host));
    app.set_calibrate_triggers(device_tools::Calibration::Triggers.available_on(&host));
    let prefs = steamdeck_toolbox::preferences::read();
    use steamdeck_toolbox::preferences::{self, Language, Preferences, Theme};
    let labels = |english: bool| {
        slint::ModelRc::new(slint::VecModel::from(
            Theme::all()
                .map(|theme| {
                    let style = theme.style();
                    slint::SharedString::from(if english {
                        style.label_en
                    } else {
                        style.label_zh
                    })
                })
                .collect::<Vec<_>>(),
        ))
    };
    app.set_themes_en(labels(true));
    app.set_themes_zh(labels(false));
    apply_preferences(&app, prefs);
    let weak_theme = app.as_weak();
    app.on_save_preferences(move |language, index| {
        let (Some(app), Some(language), Some(theme)) = (
            weak_theme.upgrade(),
            Language::from_index(language),
            Theme::from_index(index),
        ) else {
            return;
        };
        apply_theme(&app, theme);
        app.set_english(language.english());
        if let Err(e) = preferences::write(Preferences { language, theme }) {
            eprintln!("Could not save preferences: {e}");
        }
    });
    let search_epoch = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let page_search = search_epoch.clone();
    let weak = app.as_weak();
    let refresh = refresh::Refresh::default();
    let page_load = refresh.clone();
    app.on_load(move |index| {
        let Some(app) = weak.upgrade() else { return };
        // Background reads must never trap the user on a slow page. A preview
        // or an executing action still owns the current page until it finishes.
        if app.get_operation_running()
            || app.get_confirming()
            || ((app.get_busy() || app.get_inventory_pending()) && app.get_page() == index)
        {
            return;
        }
        if app.get_page() != index {
            app.set_task_result(false);
            app.set_notice_zh("".into());
            app.set_notice_en("".into());
        }
        page_search.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        app.set_online_state(0);
        app.set_page(index);
        app.set_busy(true);
        app.set_summary_zh("正在读取……".into());
        app.set_summary_en("Reading…".into());
        page_load.start(&app);
    });
    let weak = app.as_weak();
    let epoch_for_search = search_epoch.clone();
    app.on_online_search(move |system, query| {
        let Some(app) = weak.upgrade() else { return };
        let ticket = epoch_for_search.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let epoch = epoch_for_search.clone();
        app.set_online_query(query.clone());
        app.set_online_system(system);
        app.set_online_state(1);
        app.set_online_rows(Default::default());
        let weak = weak.clone();
        std::thread::spawn(move || {
            let scope = if system {
                flatpak::Scope::System
            } else {
                flatpak::Scope::User
            };
            let result = flatpak::search_online(scope, &query);
            let _ = weak.upgrade_in_event_loop(move |app| {
                if epoch.load(std::sync::atomic::Ordering::Relaxed) != ticket {
                    return;
                }
                match result {
                    Ok(rows) => {
                        use slint::Model;
                        let installed = app.get_installed_rows();
                        let present = |id: &str, system: bool| {
                            installed.iter().any(|item| {
                                item.system == system
                                    && steamdeck_toolbox::catalog::canon(&item.id)
                                        == steamdeck_toolbox::catalog::canon(id)
                            })
                        };
                        let empty = rows.is_empty();
                        let rows = rows
                            .into_iter()
                            .map(|row| CatalogRow {
                                category: refresh::category(&row.id),
                                version: Default::default(),
                                id: row.id.as_str().into(),
                                name_en: row.name.clone().into(),
                                name_zh: row.name.into(),
                                user: (!system && row.installed) || present(&row.id, false),
                                system: (system && row.installed) || present(&row.id, true),
                            })
                            .collect::<Vec<_>>();
                        app.set_online_rows(std::rc::Rc::new(slint::VecModel::from(rows)).into());
                        app.set_online_state(if empty { 3 } else { 2 });
                    }
                    Err(_) => app.set_online_state(4),
                }
            });
        });
    });
    executor::bind(&app, refresh, search_epoch);
    app.invoke_load(if clover_only { 7 } else { 0 });
    if !clover_only && platform_tools {
        let weak = app.as_weak();
        std::thread::spawn(move || {
            use steamdeck_toolbox::startup_cache::{
                OnlineResult, ResultState, check, check_online,
            };
            let (zh, en) = match check_online() {
                Ok(OnlineResult::Current) => (
                    "在线更新：已核验渠道与当前版本一致。".into(),
                    "Online updates: verified feed matches the active release.".into(),
                ),
                Ok(OnlineResult::Available(version)) => (
                    format!("在线更新：发现已验签的新版 {version}；未下载安装。"),
                    format!(
                        "Online update {version} has signed metadata. Not downloaded or installed."
                    ),
                ),
                Err(e) => {
                    eprintln!("HTTPS startup update check refused: {e}");
                    (
                        "在线更新检查未完成；可运行 --check-startup-https 查看原因。".into(),
                        "Online update check not completed. Run --check-startup-https for details."
                            .into(),
                    )
                }
                Ok(OnlineResult::Disabled) => match check() {
                    Ok(ResultState::Disabled) => return,
                    Ok(ResultState::UpToDateInCache) => (
                        "离线更新：缓存中没有新版。".into(),
                        "Offline updates: no newer version in this cache.".into(),
                    ),
                    Ok(ResultState::Available(version)) => (
                        format!("离线更新：当前选定版有已核验升级 {version}，未安装。"),
                        format!(
                            "Offline update {version} verified for the selected release. Not installed."
                        ),
                    ),
                    Err(e) => {
                        eprintln!("Startup update check refused: {e}");
                        (
                        "离线更新检查未完成；可运行 --check-startup-cache 查看原因。".into(),
                        "Offline update check not completed. Run --check-startup-cache for details.".into(),
                    )
                    }
                },
            };
            let _ = weak.upgrade_in_event_loop(move |app| {
                app.set_startup_update_zh(zh.into());
                app.set_startup_update_en(en.into());
            });
        });
    }
    app.run()
}

fn action_cli(args: &[String]) -> ExitCode {
    let Some(op) = args.first() else {
        eprintln!("Missing operation.");
        return ExitCode::from(2);
    };
    let mut scope = flatpak::Scope::User;
    let mut seen_scope = false;
    let mut apply = false;
    let mut target = None;
    for arg in &args[1..] {
        match arg.as_str() {
            "--apply" if !apply => apply = true,
            "--system" | "--user" if !seen_scope => {
                seen_scope = true;
                if arg == "--system" {
                    scope = flatpak::Scope::System;
                }
            }
            s if !s.starts_with('-') && target.is_none() => target = Some(s),
            _ => {
                eprintln!("Invalid argument: {arg}");
                return ExitCode::from(2);
            }
        }
    }
    match Action::parse(op, scope, target.unwrap_or("")) {
        Ok(action) if !action.allowed_on(system::BuildArchitecture::current()) => {
            eprintln!("This action is not available on this build architecture; no changes made.");
            ExitCode::FAILURE
        }
        Ok(action) if !apply => {
            println!(
                "Plan: {}\nNo changes made. Add --apply to confirm.",
                action.plan(true)
            );
            ExitCode::SUCCESS
        }
        Ok(action) => match action.execute(&AtomicBool::new(false)) {
            Ok(detail) => {
                println!("Done. {}", detail.unwrap_or_default());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let command = args.first().map(String::as_str);
    if !system::BuildArchitecture::current().allows_platform_tools()
        && matches!(
            command,
            Some(
                "--check-startup-cache"
                    | "--check-startup-https"
                    | "--managed-release"
                    | "--check-cached-update"
                    | "--upgrade-release"
                    | "--select-release"
                    | "--stage-release"
                    | "--prepare-release-manifest"
                    | "--verify-release"
                    | "--stage-release-feed"
                    | "--install-release-feed"
                    | "--decky-state-restore"
                    | "--decky-state-park"
                    | "--decky-state-reapply"
                    | "--decky-state-backup"
                    | "--decky-state-rehearse"
                    | "--clover-order-plan"
                    | "--clover-settings"
                    | "--check-watt-legacy-trust"
                    | "--legacy-desktop"
            )
        )
    {
        eprintln!("This command is not available on this build architecture; no changes made.");
        return ExitCode::FAILURE;
    }
    match command {
        Some("--help" | "-h") => println!(
            "SteamOS Toolbox\n\nRun without arguments for the desktop app.\n  --register-desktop-icons --apply    Register window icons for the current user\nProton actions accept a -flatpak suffix to select Flatpak Steam.\n--import-legacy-preferences [--apply]\n--prepare-release-manifest ARCHIVE\n--install-release-feed PRIVATE_FEED --public-key HEX --to NEW_ABSOLUTE_DIR [--apply]\n--stage-release-feed ARCHIVE MANIFEST SIGNATURE --public-key HEX --to NEW_ABSOLUTE_DIR [--apply]\n--verify-release ARCHIVE MANIFEST SIGNATURE --public-key HEX\n--stage-release ARCHIVE MANIFEST SIGNATURE --public-key HEX --to NEW_ABSOLUTE_DIR\n--check-watt-legacy-trust DER_SHA256\n--legacy-desktop park|restore [--apply]\n--check-startup-cache\n--check-startup-https\n--managed-release init|upgrade ARCHIVE MANIFEST SIGNATURE --public-key HEX --to PRIVATE_DIR [--apply]\n--managed-release status|rollback --public-key HEX --to PRIVATE_DIR [--apply only for rollback]\n--managed-release launch --public-key HEX --to PRIVATE_DIR [--version]\n--managed-release shortcut --public-key HEX --to PRIVATE_DIR [--apply]\n--managed-release fetch HTTPS_DIRECTORY --public-key HEX --to PRIVATE_DIR [--apply]\n--check-cached-update CACHE --public-key HEX --to PRIVATE_DIR --current ARCHIVE MANIFEST SIGNATURE\n--upgrade-release ARCHIVE MANIFEST SIGNATURE --public-key HEX --to PRIVATE_DIR --replace CURRENT_ARCHIVE CURRENT_MANIFEST CURRENT_SIGNATURE [--apply]\n--select-release ARCHIVE MANIFEST SIGNATURE --public-key HEX --to PRIVATE_DIR [--replace CURRENT_ARCHIVE CURRENT_MANIFEST CURRENT_SIGNATURE]\n--decky-state-backup [--apply]\n--decky-state-rehearse decky-state-ID [--apply]\n--decky-state-restore|--decky-state-park|--decky-state-reapply decky-state-ID settings|data [--apply]\n--clover-settings opens the standalone settings window.\n--clover-order-plan MOUNT previews a verified existing Clover entry first, read only.\n--search-flathub QUERY [--user|--system]\n--inspect system|flatpak|caches|manage|advanced|gaming|decky-store|decky-services|decky-retirement|decky-user-retirement|watt-legacy-anchor|clover|device [--en]\n--action steam-cache-reset|steam-cache-restore|steam-config-reset|steam-config-restore|gamescope-reset|gamescope-restore [--apply] (Steam actions also accept a -flatpak suffix; quit Steam and Gamescope first)\n--action flathub|flathub-mirror|install|catalog-install|online-install|flatpak-launch|flatpak-shortcut|uninstall|update|ge-install|ge-remove|proton-offline|proton-external-park|proton-external-restore|cachy-install|cachy-remove|dw-install|dw-remove|shader-backup|shader-restore|shader-purge|compat-backup|compat-restore|compat-purge|game-install|game-launch|game-guide|vendor-guide|zram-export|zram-pause|zram-resume|deck-calibrate-sticks|deck-calibrate-triggers|hosts-steam-draft|ntfs-image-boot-rehearse|ntfs-image-backup-boot-rehearse|ntfs-image-zeroed-primary-rehearse|ntfs-image-zeroed-backup-rehearse|ntfs-draft|ntfs-rollback|ntfs-mount-ro|ntfs-unmount|ntfs-check|ntfs-flags|ntfs-hibernation|ntfs-windows-recovery|ntfs-boot-capture|ntfs-register-ro|ntfs-unregister|clover-backup|clover-rehearse|clover-esp-backup|clover-esp-rehearse|clover-esp-verify|esp-image-capture|esp-image-import|esp-image-verify|esp-image-rehearse|clover-upstream-stage|clover-upstream-candidate|clover-upstream-migrate|clover-upstream-migrate-display|clover-release-stage|clover-release-verify|clover-release-rehearse|clover-restore-missing|clover-restore-park|clover-install-new|clover-vendor-install-new|clover-vendor-install-park|clover-install-rollback|clover-primary-reinstall|clover-primary-rollback|clover-tree-replace|clover-tree-rollback|clover-tree-recover|clover-loader-update|clover-loader-rollback|clover-settings-draft|clover-settings-apply|clover-settings-rollback|clover-settings-shortcut|toolbox-desktop-shortcut|decky-plugin-install|decky-plugin-update|decky-plugin-remove|decky-plugin-restore|decky-vendor-install|decky-vendor-update|decky-store-install|decky-store-update|decky-user-park|decky-user-restore|decky-service-install|decky-service-install-stopped|decky-service-update|decky-service-rollback-update|decky-service-activate|decky-service-remove|decky-service-start|decky-service-stop|lsfg-flatpak-install|lsfg-flatpak-remove|lsfg-native-install|lsfg-native-remove|lsfg-native-restore|ubisoft-export-installer|epic-export-installer|battlenet-export-installer|ubisoft-install|ubisoft-launch|ubisoft-remove|ubisoft-restore|epic-install|epic-launch|epic-remove|epic-restore|battlenet-install|battlenet-launch|battlenet-remove|battlenet-restore|asklink-stage|asklink-setup|asklink-uninstall|asklink-reinstall|asklink-verify|asklink-park|asklink-restore|anydesk-install|anydesk-update|anydesk-launch|anydesk-remove|krdc-update|asklink-install|asklink-launch|asklink-remove|asklink-purge|anydesk-legacy-park|anydesk-legacy-restore|krdc-install|krdc-launch|krdc-remove|watt-install|watt-launch|watt-remove|watt-restore [target] [--user|--system] [--apply]"
        ),
        Some("--version" | "-V") => println!("SteamOS Toolbox {}", env!("CARGO_PKG_VERSION")),
        Some("--register-desktop-icons") if args.len() == 2 && args[1] == "--apply" => {
            if let Err(e) = steamdeck_toolbox::shortcuts::register_desktop_icons() {
                eprintln!("Cannot register desktop icons: {e}");
                return ExitCode::FAILURE;
            }
            println!("Registered SteamOS Toolbox desktop icons for the current user.");
        }
        Some("--search-flathub") if (2..=3).contains(&args.len()) => {
            let scope = match args.get(2).map(String::as_str) {
                None | Some("--user") => flatpak::Scope::User,
                Some("--system") => flatpak::Scope::System,
                _ => return ExitCode::from(2),
            };
            match flatpak::search_online(scope, &args[1]) {
                Ok(rows) => {
                    for row in rows {
                        println!(
                            "{}\t{}{}",
                            row.id,
                            row.name,
                            if row.installed { " [installed]" } else { "" }
                        );
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--check-watt-legacy-trust") if args.len() == 2 => {
            match steamdeck_toolbox::watt_legacy_anchor::check_system_tls_bundle(&args[1]) {
                Ok((total, matches)) => println!(
                    "Generated SteamOS TLS bundle: {matches} matching certificate(s) among {total}. Other trust stores and applications were not checked. Nothing was changed."
                ),
                Err(e) => {
                    eprintln!("Generated SteamOS TLS bundle result unknown: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--legacy-desktop")
            if matches!(args.len(), 2 | 3) && (args.len() == 2 || args[2] == "--apply") =>
        {
            let restore = match args[1].as_str() {
                "park" => false,
                "restore" => true,
                _ => return ExitCode::from(2),
            };
            match steamdeck_toolbox::shortcuts::legacy_desktop(restore, args.len() == 3) {
                Ok(message) => println!("{message}"),
                Err(e) => {
                    eprintln!("Legacy Desktop action refused: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--check-startup-cache") if args.len() == 1 => {
            use steamdeck_toolbox::startup_cache::{ResultState, check};
            match check() {
                Ok(ResultState::Disabled) => println!("Startup cache check is disabled."),
                Ok(ResultState::UpToDateInCache) => {
                    println!("No newer compatible startup cache package. Nothing was installed.")
                }
                Ok(ResultState::Available(version)) => {
                    println!("Verified startup cache update {version}. Nothing was installed.")
                }
                Err(e) => {
                    eprintln!("Startup cache check refused: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--check-startup-https") if args.len() == 1 => {
            use steamdeck_toolbox::startup_cache::{OnlineResult, check_online};
            match check_online() {
                Ok(OnlineResult::Disabled) => println!("HTTPS startup update check is disabled."),
                Ok(OnlineResult::Current) => {
                    println!("Verified HTTPS feed matches the active release.")
                }
                Ok(OnlineResult::Available(version)) => {
                    println!(
                        "Verified HTTPS update metadata {version}. No archive downloaded or installed."
                    )
                }
                Err(e) => {
                    eprintln!("HTTPS startup update check refused: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--managed-release") => {
            use std::path::Path;
            use steamdeck_toolbox::release_verify::{SignedRelease, managed};
            let result = match args.get(1).map(String::as_str) {
                Some("init" | "upgrade")
                    if matches!(args.len(), 9 | 10)
                        && args[5] == "--public-key"
                        && args[7] == "--to"
                        && (args.len() == 9 || args[9] == "--apply") =>
                {
                    let apply = args.len() == 10;
                    managed::install(
                        Path::new(&args[8]),
                        SignedRelease {
                            archive: Path::new(&args[2]),
                            manifest: Path::new(&args[3]),
                            signature: Path::new(&args[4]),
                        },
                        &args[6],
                        args[1] == "init",
                        apply,
                    )
                    .map(|release| {
                        format!(
                            "{} managed release {}. Not launched.",
                            if apply {
                                "Activated"
                            } else {
                                "Verified (not activated)"
                            },
                            release.version
                        )
                    })
                }
                Some("fetch")
                    if matches!(args.len(), 7 | 8)
                        && args[3] == "--public-key"
                        && args[5] == "--to"
                        && (args.len() == 7 || args[7] == "--apply") =>
                {
                    use steamdeck_toolbox::release_verify::network::{Update, fetch};
                    fetch(&args[2], &args[4], Path::new(&args[6]), args.len() == 8).map(|update| {
                        match update {
                            Update::Current => "No newer version in this signed feed.".into(),
                            Update::Preview(version) => format!(
                                "Signed feed advertises {version}. Archive not downloaded; nothing changed."
                            ),
                            Update::Activated(version) => format!(
                                "Downloaded and activated verified release {version}. Not started."
                            ),
                        }
                    })
                }
                Some("launch" | "shortcut")
                    if matches!(args.len(), 6 | 7)
                        && args[2] == "--public-key"
                        && args[4] == "--to"
                        && (args.len() == 6
                            || (args[1] == "launch" && args[6] == "--version")
                            || (args[1] == "shortcut" && args[6] == "--apply")) =>
                {
                    let store = Path::new(&args[5]);
                    let key = &args[3];
                    if args[1] == "launch" {
                        managed::launch(store, key, args.len() == 7).map(|()| String::new())
                    } else {
                        let apply = args.len() == 7;
                        steamdeck_toolbox::shortcuts::managed_shortcut(store, key, apply).map(
                            |path| {
                                format!(
                                    "{} managed shortcut: {}.",
                                    if apply {
                                        "Created"
                                    } else {
                                        "Preview (no writes)"
                                    },
                                    path.display()
                                )
                            },
                        )
                    }
                }
                Some("status" | "rollback")
                    if matches!(args.len(), 6 | 7)
                        && args[2] == "--public-key"
                        && args[4] == "--to"
                        && (args.len() == 6 || (args[1] == "rollback" && args[6] == "--apply")) =>
                {
                    let dir = Path::new(&args[5]);
                    let key = &args[3];
                    if args[1] == "status" {
                        managed::status(dir, key).map(|s| {
                            format!(
                                "Active managed release {}. Previous: {}.",
                                s.active.version,
                                s.previous
                                    .map(|p| p.version)
                                    .unwrap_or_else(|| "none".into())
                            )
                        })
                    } else {
                        managed::rollback(dir, key, args.len() == 7).map(|r| {
                            format!(
                                "{} managed release {}. Not launched.",
                                if args.len() == 7 {
                                    "Restored"
                                } else {
                                    "Verified rollback to"
                                },
                                r.version
                            )
                        })
                    }
                }
                _ => return ExitCode::from(2),
            };
            match result {
                Ok(message) => println!("{message}"),
                Err(error) => {
                    eprintln!("Managed release action failed: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--install-release-feed")
            if matches!(args.len(), 6 | 7)
                && args[2] == "--public-key"
                && args[4] == "--to"
                && (args.len() == 6 || args[6] == "--apply") =>
        {
            use std::path::Path;
            let apply = args.len() == 7;
            match steamdeck_toolbox::release_verify::feed::install(
                Path::new(&args[1]),
                &args[3],
                Path::new(&args[5]),
                apply,
            ) {
                Ok(result) => println!(
                    "{} {} in {}. Key SHA-256: {}. No program started.",
                    if apply {
                        "Installed private Toolbox release"
                    } else {
                        "Preview only (no installation). Verified complete Toolbox release"
                    },
                    result.version,
                    args[5],
                    result.key_sha256
                ),
                Err(error) => {
                    eprintln!("Offline installation refused: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--stage-release-feed")
            if matches!(args.len(), 8 | 9)
                && args[4] == "--public-key"
                && args[6] == "--to"
                && (args.len() == 8 || args[8] == "--apply") =>
        {
            use std::path::Path;
            use steamdeck_toolbox::release_verify::{SignedRelease, feed};
            let release = SignedRelease {
                archive: Path::new(&args[1]),
                manifest: Path::new(&args[2]),
                signature: Path::new(&args[3]),
            };
            let apply = args.len() == 9;
            match feed::stage(release, &args[5], Path::new(&args[7]), apply) {
                Ok(result) if apply => println!(
                    "Staged private release feed {}. Key SHA-256: {}. Nothing was uploaded.",
                    result.version, result.key_sha256
                ),
                Ok(result) => println!(
                    "Verified release feed {}. Key SHA-256: {}. No directory published; add --apply to stage a local copy.",
                    result.version, result.key_sha256
                ),
                Err(error) => {
                    eprintln!("Release feed refused: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--check-cached-update")
            if args.len() == 10
                && args[2] == "--public-key"
                && args[4] == "--to"
                && args[6] == "--current" =>
        {
            use std::path::Path;
            use steamdeck_toolbox::release_verify::{SignedRelease, check_cached_update};
            let current = SignedRelease {
                archive: Path::new(&args[7]),
                manifest: Path::new(&args[8]),
                signature: Path::new(&args[9]),
            };
            match check_cached_update(Path::new(&args[1]), current, &args[3], Path::new(&args[5])) {
                Ok(Some(v)) => println!(
                    "Verified cached update {}. Nothing was installed.",
                    v.version
                ),
                Ok(None) => {
                    println!("No newer compatible package in this cache. Nothing was installed.")
                }
                Err(e) => {
                    eprintln!("Cached update check refused: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--upgrade-release")
            if matches!(args.len(), 12 | 13)
                && args[4] == "--public-key"
                && args[6] == "--to"
                && args[8] == "--replace"
                && (args.len() == 12 || args[12] == "--apply") =>
        {
            use std::path::Path;
            use steamdeck_toolbox::release_verify::{SignedRelease, upgrade};
            let input = |i: usize| SignedRelease {
                archive: Path::new(&args[i]),
                manifest: Path::new(&args[i + 1]),
                signature: Path::new(&args[i + 2]),
            };
            let apply = args.len() == 13;
            match upgrade(input(1), input(9), &args[5], Path::new(&args[7]), apply) {
                Ok(v) if apply => println!("Selected verified upgrade {}. Not started.", v.version),
                Ok(v) => println!(
                    "Verified upgrade {}. No changes to selected desktop. Add --apply to confirm.",
                    v.version
                ),
                Err(e) => {
                    eprintln!("Release upgrade refused: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--select-release")
            if matches!(args.len(), 8 | 12)
                && args[4] == "--public-key"
                && args[6] == "--to"
                && (args.len() == 8 || args[8] == "--replace") =>
        {
            use std::path::Path;
            use steamdeck_toolbox::release_verify::{SignedRelease, select};
            let input = |i: usize| SignedRelease {
                archive: Path::new(&args[i]),
                manifest: Path::new(&args[i + 1]),
                signature: Path::new(&args[i + 2]),
            };
            match select(
                input(1),
                (args.len() == 12).then(|| input(9)),
                &args[5],
                Path::new(&args[7]),
            ) {
                Ok(v) => println!(
                    "Selected verified SteamOS Toolbox {} in selected-steamos-toolbox. Not started.",
                    v.version
                ),
                Err(e) => {
                    eprintln!("Release selection failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--stage-release")
            if args.len() == 8 && args[4] == "--public-key" && args[6] == "--to" =>
        {
            use std::path::Path;
            match steamdeck_toolbox::release_verify::stage(
                Path::new(&args[1]),
                Path::new(&args[2]),
                Path::new(&args[3]),
                &args[5],
                Path::new(&args[7]),
            ) {
                Ok(v) => println!(
                    "Staged verified SteamOS Toolbox {} with supplied key SHA-256 {}. Not activated.",
                    v.version, v.key_sha256
                ),
                Err(e) => {
                    eprintln!("Release staging failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--import-legacy-preferences")
            if args.len() == 1 || args == ["--import-legacy-preferences", "--apply"] =>
        {
            let apply = args.len() == 2;
            match steamdeck_toolbox::preferences::import_legacy(apply) {
                Ok(pref) => {
                    println!(
                        "{}: language={}, appearance={}.",
                        if apply { "Imported" } else { "Preview only" },
                        pref.language.id(),
                        pref.theme.id()
                    );
                    if !apply {
                        println!("No changes made. Add --apply to confirm.");
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--prepare-release-manifest") if args.len() == 2 => {
            use std::io::Write;
            let result =
                steamdeck_toolbox::release_verify::prepare_manifest(std::path::Path::new(&args[1]))
                    .and_then(|bytes| std::io::stdout().lock().write_all(&bytes));
            if let Err(error) = result {
                eprintln!("Release manifest preparation failed: {error}");
                return ExitCode::FAILURE;
            }
        }
        Some("--verify-release") if args.len() == 6 && args[4] == "--public-key" => {
            use std::path::Path;
            match steamdeck_toolbox::release_verify::verify(
                Path::new(&args[1]),
                Path::new(&args[2]),
                Path::new(&args[3]),
                &args[5],
            ) {
                Ok(v) => println!(
                    "Verified SteamOS Toolbox {} with supplied key SHA-256 {}. Not installed.",
                    v.version, v.key_sha256
                ),
                Err(e) => {
                    eprintln!("Release verification failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--action") => return action_cli(&args[1..]),
        Some("--decky-state-restore" | "--decky-state-park" | "--decky-state-reapply")
            if matches!(args.len(), 3 | 4)
                && clover::valid_decky_state_id(&args[1])
                && matches!(args[2].as_str(), "settings" | "data")
                && (args.len() == 3 || args[3] == "--apply") =>
        {
            use clover::DeckyMove;
            let op = match args[0].as_str() {
                "--decky-state-park" => DeckyMove::Park,
                "--decky-state-reapply" => DeckyMove::Reapply,
                _ => DeckyMove::Restore,
            };
            if args.len() == 3 {
                println!(
                    "Plan: {}. Requires the exact stopped user service and absence of legacy services. No changes made.",
                    match op {
                        DeckyMove::Park =>
                            "Move only the verified restored directory back to the private backup",
                        DeckyMove::Reapply =>
                            "Move the same verified parked directory back into a missing destination, without overwriting anything",
                        DeckyMove::Restore =>
                            "Restore only the selected data into a missing directory without overwriting anything",
                    }
                );
                return ExitCode::SUCCESS;
            }
            return match clover::decky_state_restore(&args[1], &args[2], op) {
                Ok(path) => {
                    println!("Verified Decky data: {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("--decky-state-backup" | "--decky-state-rehearse") => {
            let tail = &args[1..];
            let target = if args[0] == "--decky-state-backup" {
                match tail {
                    [] | [_] if tail.is_empty() || tail[0] == "--apply" => None,
                    _ => return ExitCode::from(2),
                }
            } else {
                match tail {
                    [id] | [id, _]
                        if clover::valid_decky_state_id(id)
                            && (tail.len() == 1 || tail[1] == "--apply") =>
                    {
                        Some(id.as_str())
                    }
                    _ => return ExitCode::from(2),
                }
            };
            if args.last().map(String::as_str) != Some("--apply") {
                println!(
                    "Plan: Copy only Decky settings and runtime data into a new private directory. No service or plugin code will be touched. No changes made."
                );
                return ExitCode::SUCCESS;
            }
            return match clover::decky_state_snapshot(target) {
                Ok(path) => {
                    println!("Verified private Decky data copy: {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("--clover-order-plan") if args.len() == 2 => {
            match clover::firmware::plan_first(&args[1]) {
                Ok(plan) => {
                    let sequence = |ids: &[u16]| {
                        ids.iter()
                            .map(|n| format!("Boot{n:04X}"))
                            .collect::<Vec<_>>()
                            .join(" → ")
                    };
                    println!("Clover: Boot{:04X}", plan.clover);
                    println!("Current BootOrder: {}", sequence(&plan.before));
                    if plan.before == plan.after {
                        println!("Clover is already first in BootOrder.");
                    } else {
                        println!("Proposed BootOrder: {}", sequence(&plan.after));
                    }
                    if let Some(next) = plan.next {
                        println!("BootNext: Boot{next:04X} (unchanged; takes priority once).");
                    }
                    println!("Read only. No firmware or disk changes.");
                }
                Err(e) => {
                    eprintln!("Cannot generate a verified Clover order plan: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--inspect") if args.len() == 2 || (args.len() == 3 && args[2] == "--en") => {
            if args[1] == "watt-legacy-anchor" {
                println!("{}", steamdeck_toolbox::watt_legacy_anchor::inspect());
                return ExitCode::SUCCESS;
            }
            if args[1] == "decky-user-retirement" {
                println!("{}", decky_retirement::user::inspect(args.len() == 3));
                return ExitCode::SUCCESS;
            }
            if args[1] == "decky-retirement" {
                print!("{}", decky_retirement::report(args.len() == 3));
                return ExitCode::SUCCESS;
            }
            if args[1] == "decky-services" {
                print!("{}", decky_status::report(args.len() == 3));
                return ExitCode::SUCCESS;
            }
            let view = match args[1].as_str() {
                "system" => View::System,
                "flatpak" => View::Flatpak,
                "caches" => View::Caches,
                "manage" => View::Manage,
                "advanced" => View::Advanced,
                "gaming" => View::Gaming,
                "decky-store" => View::DeckyStore,
                "clover" => View::Clover,
                "device" => View::Device,
                _ => {
                    eprintln!("Expected system, flatpak, caches, manage, advanced or gaming.");
                    return ExitCode::from(2);
                }
            };
            let data = report(view);
            print!("{}", if args.len() == 3 { data.en } else { data.zh });
            if data.failed {
                return ExitCode::FAILURE;
            }
        }
        None => {
            let alias = env::args_os().next().is_some_and(|arg| {
                std::path::Path::new(&arg)
                    .file_name()
                    .is_some_and(|name| name == "clover-settings")
            });
            return run_gui(alias);
        }
        Some("--clover-settings") if args.len() == 1 => return run_gui(true),
        _ => {
            eprintln!("Unknown arguments. See --help.");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

fn run_gui(clover_only: bool) -> ExitCode {
    if clover_only && !system::BuildArchitecture::current().allows_platform_tools() {
        eprintln!("Clover settings are unavailable on this build architecture.");
        return ExitCode::FAILURE;
    }
    #[cfg(feature = "gui")]
    {
        if let Err(error) = gui(clover_only) {
            eprintln!("Unable to open the desktop UI: {error}. Try --inspect system.");
            return ExitCode::FAILURE;
        }
        ExitCode::SUCCESS
    }
    #[cfg(not(feature = "gui"))]
    {
        let _ = clover_only;
        eprintln!("This build has no desktop UI. Try --inspect clover.");
        ExitCode::FAILURE
    }
}

#[cfg(all(test, feature = "gui"))]
#[path = "../tests/gui/deck_flow.rs"]
mod deck_flow;

#[cfg(all(test, feature = "gui"))]
mod render_tests {
    use super::*;
    use slint::{
        ComponentHandle, PhysicalSize, Rgb8Pixel,
        platform::{
            Platform, PlatformError, WindowAdapter, set_platform,
            software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        },
    };
    use std::rc::Rc;

    struct Headless(Rc<MinimalSoftwareWindow>);
    impl Platform for Headless {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn disk_tools_are_available_without_windows_boot_evidence() {
        use slint::Model;
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = menus::create().unwrap();
        gui.set_page(4);
        for (group, first) in [(1, "ntfs-register-ro"), (3, "ntfs-windows-recovery")] {
            gui.set_system_group(group);
            assert!(gui.get_disk_tools());
            let choices = gui.get_disk_choices();
            assert_eq!(choices.row_data(0).unwrap().op, first);
            for item in choices.iter() {
                assert_eq!(menus::is_ntfs_repair(&item.op), group == 3);
            }
        }
        gui.set_limited_architecture(true);
        assert!(!gui.get_disk_tools());
    }

    #[test]
    fn remote_menu_routes_the_same_command_in_both_languages() {
        use slint::Model;
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = menus::create().unwrap();
        executor::bind(&gui, refresh::Refresh::default(), Default::default());
        let options = gui.get_remote_choices();
        for english in [false, true] {
            gui.set_english(english);
            let labels = gui.invoke_menu_labels(options.clone(), english);
            assert_eq!(labels.row_count(), options.row_count());
            for (index, row) in options.iter().enumerate() {
                let label = labels.row_data(index).unwrap();
                assert_eq!(label, if english { row.en } else { row.zh });
                assert!(!label.is_empty());
                gui.invoke_preview(row.op, false, row.target);
                assert!(gui.get_confirming(), "{label}");
                gui.invoke_reject();
                assert!(!gui.get_confirming());
            }
        }
    }

    #[test]
    fn selection_is_bounded_and_confirmation_keeps_scope_and_ids() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = menus::create().unwrap();
        executor::bind(&gui, refresh::Refresh::default(), Default::default());
        let mut ids = slint::SharedString::new();
        for n in 0..41 {
            ids = gui.invoke_catalog_toggle(ids, format!("org.example.Item{n}").into(), true);
        }
        assert_eq!(gui.invoke_catalog_count(ids.clone()), 40);
        assert!(!gui.invoke_catalog_contains(ids.clone(), "org.example.Item40".into()));
        ids = gui.invoke_catalog_toggle(ids, "org.example.Item0".into(), false);
        assert_eq!(gui.invoke_catalog_count(ids), 39);
        gui.set_installed_rows(slint::ModelRc::new(slint::VecModel::from(vec![
            CatalogRow {
                id: "com.qq.QQ".into(),
                user: true,
                name_zh: "User QQ".into(),
                ..Default::default()
            },
            CatalogRow {
                id: "com.qq.QQ".into(),
                system: true,
                name_zh: "System QQ".into(),
                ..Default::default()
            },
        ])));
        gui.invoke_preview("uninstall".into(), true, "com.qq.QQ".into());
        let text = gui.get_notice_zh();
        assert!(
            text.contains("System QQ") && text.contains("com.qq.QQ") && !text.contains("User QQ")
        );
        gui.invoke_reject();
        assert!(!gui.get_confirming());
    }

    #[test]
    fn task_filters_keep_late_success_distinct_from_failure() {
        use slint::Model;
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = menus::create().unwrap();
        let tasks = slint::ModelRc::new(slint::VecModel::from(vec![
            TaskRow {
                success: true,
                requested: true,
                ..Default::default()
            },
            TaskRow {
                success: false,
                requested: true,
                ..Default::default()
            },
            TaskRow {
                success: true,
                requested: false,
                ..Default::default()
            },
        ]));
        for (idx, count) in [(0, 3), (1, 1), (2, 2), (3, 2)] {
            assert_eq!(
                gui.invoke_filter_tasks(tasks.clone(), idx).row_count(),
                count
            );
        }
        executor::finish(
            &gui,
            executor::Effect::Apply,
            false,
            Ok(None),
            std::time::Duration::from_secs(2),
            true,
            None,
        );
        assert!(
            gui.get_notice_en()
                .contains("Completed despite cancellation")
        );
        assert!(gui.get_notice_zh().contains("仍已完成"));
    }

    #[test]
    fn task_search_combines_dates_languages_and_independent_status_filters() {
        use slint::Model;
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = menus::create().unwrap();
        let tasks = slint::ModelRc::new(slint::VecModel::from(vec![
            TaskRow {
                zh: "备份着色器".into(),
                en: "Back up shaders".into(),
                stamp: "2026-12-01  11:53".into(),
                hint_en: "Check free space".into(),
                requested: true,
                ..Default::default()
            },
            TaskRow {
                en: "Restore shaders".into(),
                stamp: "2026-11-01  11:53".into(),
                success: true,
                ..Default::default()
            },
        ]));
        for (query, count) in [
            ("   ", 2),
            ("sHaDerS", 2),
            (" SHADERS   备份  2026-12 ", 1),
            ("space 备份", 1),
            ("space restore", 0),
            ("/home/deck", 0),
        ] {
            let found = gui.invoke_search_tasks(tasks.clone(), query.into());
            assert_eq!(found.row_count(), count, "{query}");
        }
        let found = gui.invoke_search_tasks(tasks, "space".into());
        for (filter, count) in [(0, 1), (1, 1), (2, 0), (3, 1)] {
            assert_eq!(
                gui.invoke_filter_tasks(found.clone(), filter).row_count(),
                count
            );
        }
    }

    #[test]
    fn task_back_preserves_search_and_never_applies_or_interrupts_actions() {
        use slint::platform::{Key, WindowEvent};
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window.clone()))).is_ok());
        let gui = menus::create().unwrap();
        gui.show().unwrap();
        window.set_size(PhysicalSize::new(1096, 664));
        let weak = gui.as_weak();
        gui.on_load(move |index| weak.upgrade().unwrap().set_page(index));
        gui.on_preview(|_, _, _| panic!("history links must not invoke previews"));
        gui.on_confirm(|| panic!("Escape must not confirm"));
        gui.on_cancel_operation(|| panic!("Escape must not stop a running task"));
        let weak = gui.as_weak();
        gui.on_reject(move || weak.upgrade().unwrap().set_confirming(false));
        let escape = || {
            window.dispatch_event(WindowEvent::KeyPressed {
                text: Key::Escape.into(),
            });
            window.dispatch_event(WindowEvent::KeyReleased {
                text: Key::Escape.into(),
            });
        };
        let link = TaskRow {
            page: 4,
            group: 3,
            ..Default::default()
        };
        gui.set_page(11);
        gui.set_task_filter(1);
        gui.set_task_query("ntfs".into());
        gui.set_limited_architecture(true);
        gui.invoke_open_task(link.clone());
        assert_eq!(gui.get_page(), 11);
        gui.set_limited_architecture(false);
        gui.set_busy(true);
        gui.invoke_open_task(link.clone());
        assert_eq!(gui.get_page(), 11);
        gui.set_busy(false);
        gui.invoke_open_task(link);
        assert_eq!((gui.get_page(), gui.get_system_group()), (4, 3));
        gui.set_operation_running(true);
        escape();
        assert!(gui.get_operation_running());
        assert_eq!(gui.get_page(), 4);
        gui.set_operation_running(false);
        gui.set_confirming(true);
        gui.set_busy(true);
        escape();
        assert!(gui.get_confirming());
        gui.set_busy(false);
        escape();
        assert!(!gui.get_confirming());
        assert_eq!(gui.get_page(), 4);
        window.dispatch_event(WindowEvent::KeyPressRepeated {
            text: Key::Escape.into(),
        });
        assert_eq!(gui.get_page(), 4);
        escape();
        assert_eq!(gui.get_page(), 11);
        assert_eq!(gui.get_task_query(), "ntfs");
        assert_eq!(gui.get_task_filter(), 1);
        escape();
        assert_eq!(gui.get_page(), 11);
        assert!(gui.get_task_query().is_empty());
        assert_eq!(gui.get_task_filter(), 0);
        escape();
        assert_eq!(gui.get_page(), 0);
    }

    #[test]
    fn completion_releases_controls_without_waiting_for_another_read() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = menus::create().unwrap();
        for result in [Ok(Some("installed".to_owned())), Err("failed".to_owned())] {
            gui.set_busy(true);
            gui.set_operation_running(true);
            gui.set_cancellable(true);
            let success = result.is_ok();
            executor::finish(
                &gui,
                executor::Effect::Apply,
                false,
                result,
                std::time::Duration::ZERO,
                false,
                None,
            );
            assert!(!gui.get_busy() && !gui.get_operation_running() && !gui.get_cancellable());
            assert!(
                gui.get_notice_en()
                    .contains(if success { "installed" } else { "failed" })
            );
        }
    }

    #[test]
    fn user_service_menu_requires_supported_host_and_keeps_migration_actions_separate() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = menus::create().unwrap();
        gui.set_page(5);
        assert_eq!(gui.invoke_decky_service_action(6).as_str(), "");
        gui.set_decky_service_supported(true);
        for (idx, op) in [
            "decky-service-install",
            "decky-service-remove",
            "decky-service-start",
            "decky-service-stop",
            "decky-service-update",
            "decky-service-rollback-update",
            "decky-user-park",
            "decky-user-restore",
            "decky-service-install-stopped",
            "decky-service-activate",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(gui.invoke_decky_service_action(idx as i32).as_str(), op);
        }
        assert_eq!(gui.invoke_decky_service_action(10).as_str(), "");
        gui.set_limited_architecture(true);
        assert_eq!(gui.invoke_decky_service_action(8).as_str(), "");
    }

    #[test]
    fn asklink_menu_follows_presence_and_architecture() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window.clone()))).is_ok());
        let gui = menus::create().unwrap();
        gui.set_page(12);
        gui.set_software_tab(3);
        gui.show().unwrap();
        window.set_size(PhysicalSize::new(930, 610));
        for (state, allowed) in [
            ("empty", vec![12, 25]),
            ("staged", vec![13, 14, 21, 24]),
            ("installed", vec![13, 22, 23, 26]),
            ("parked", vec![13, 15, 24, 27]),
            ("unavailable", vec![]),
        ] {
            gui.set_asklink_state(state.into());
            let options = || {
                (12..=15)
                    .chain(21..=27)
                    .filter(|&i| gui.invoke_remote_available(i))
                    .collect::<Vec<_>>()
            };
            assert_eq!(options(), allowed);
            gui.set_limited_architecture(true);
            assert!(options().is_empty());
            gui.set_limited_architecture(false);
        }
        for english in [false, true] {
            gui.set_english(english);
            for page in [12, 4, 7] {
                gui.set_page(page);
                let mut pixels = vec![Rgb8Pixel::default(); 930 * 610];
                window.request_redraw();
                assert!(window.draw_if_needed(|renderer| {
                    renderer.render(&mut pixels, 930);
                }));
                assert!(pixels.iter().any(|p| p.r != pixels[0].r));
            }
        }
    }

    #[test]
    fn clover_live_controls_require_listed_writable_mount_and_clover_page() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = menus::create().unwrap();
        gui.set_page(7);
        assert!(!gui.get_clover_live_available());
        let mounts = Rc::new(slint::VecModel::from(vec![
            slint::SharedString::from("[ EFI ]"),
            "/esp".into(),
        ]))
        .into();
        gui.set_clover_mounts(mounts);
        assert!(gui.get_clover_live_available());
        let mounts = gui.get_clover_mounts();
        let id = "clover-settings-Opened1";
        assert!(clover_target_available(7, &mounts, &format!("/esp|{id}")));
        assert!(!clover_target_available(7, &mounts, &format!("/efi|{id}")));
        assert!(!clover_target_available(7, &mounts, "/esp-unsupported"));
        assert!(!clover_target_available(
            7,
            &mounts,
            &format!("[ EFI ]|{id}")
        ));
        assert!(!clover_target_available(4, &mounts, &format!("/esp|{id}")));
        gui.set_page(4);
        assert!(!gui.get_clover_live_available());
    }

    #[test]
    fn full_clover_controls_do_not_require_an_existing_clover_config() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = menus::create().unwrap();
        gui.set_page(7);
        assert!(!gui.get_clover_vendor_available());
        assert!(!gui.get_clover_live_available());
        let vendor = Rc::new(slint::VecModel::from(vec![
            slint::SharedString::from("[ EFI ]"),
            "/efi".into(),
        ]))
        .into();
        gui.set_clover_vendor_mounts(vendor);
        assert!(gui.get_clover_vendor_available());
        assert!(!gui.get_clover_live_available());
        let targets = gui.get_clover_vendor_mounts();
        let test = "/efi|clover-vendor-Abc123|esp-files-Xyz123";
        assert!(clover_target_available(7, &targets, test));
        assert!(!clover_target_available(
            7,
            &targets,
            "/esp|clover-vendor-Abc123|esp-files-Xyz123"
        ));
        let plan = Action::parse("clover-vendor-install-new", flatpak::Scope::User, test).unwrap();
        assert!(plan.plan(true).contains("secondary ESP /efi"));
        assert!(plan.plan(false).contains("次要 EFI 分区 /efi"));
        assert!(Action::parse("clover-vendor-install-new", flatpak::Scope::System, test).is_err());
        gui.set_english(false);
        assert!(gui.get_clover_vendor_available());
        gui.set_page(4);
        assert!(!gui.get_clover_vendor_available());
    }

    #[test]
    fn appearance_presets_render_distinct_window_backgrounds() {
        use steamdeck_toolbox::preferences::Theme;
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window.clone()))).is_ok());
        let gui = menus::create().unwrap();
        gui.show().unwrap();
        const WIDTH: usize = 930;
        const HEIGHT: usize = 610;
        window.set_size(PhysicalSize::new(WIDTH as u32, HEIGHT as u32));
        let mut pixels = vec![Rgb8Pixel::default(); WIDTH * HEIGHT];
        for theme in Theme::all() {
            apply_theme(&gui, theme);
            window.request_redraw();
            assert!(window.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, WIDTH);
            }));
            let Rgb8Pixel { r, g, b } = pixels[6 * WIDTH + 6];
            assert_eq!(
                (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
                theme.style().background,
                "Theme {}",
                theme.id(),
            );
        }
    }

    #[test]
    fn handheld_layout_keeps_refresh_and_confirmation_inside_the_window() {
        use slint::platform::{PointerEventButton, WindowEvent};
        use std::cell::Cell;
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window.clone()))).is_ok());
        let gui = menus::create().unwrap();
        gui.set_decky_releases(slint::ModelRc::new(slint::VecModel::from(vec![
            CommandChoice {
                en: "Example plugin · 1.0".into(),
                target: "42@1.0".into(),
                ..Default::default()
            },
        ])));
        gui.set_decky_service_supported(true);
        gui.set_calibrate_sticks(true);
        gui.set_calibrate_triggers(true);
        let refreshed = Rc::new(Cell::new(false));
        let signal = refreshed.clone();
        gui.on_load(move |page| signal.set(page == 0));
        gui.show().unwrap();
        for (width, height) in [(560usize, 320usize), (609, 345), (970, 548)] {
            window.set_size(PhysicalSize::new(width as u32, height as u32));
            for english in [false, true] {
                gui.set_english(english);
                let theme = if english { "light" } else { "dark" };
                apply_theme(
                    &gui,
                    steamdeck_toolbox::preferences::Theme::from_id(theme).unwrap(),
                );
                for (page, confirming, group) in
                    [0, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]
                        .into_iter()
                        .flat_map(|page| [(page, false), (page, true)])
                        .filter(|&(page, confirming)| page != 0 || !confirming)
                        .flat_map(|(page, confirming)| {
                            let groups = match page {
                                4 => 4,
                                5 => 4,
                                12 => 4,
                                13 => 2,
                                _ => 1,
                            };
                            (0..groups).map(move |group| (page, confirming, group))
                        })
                {
                    gui.set_page(page);
                    gui.set_software_tab(if page == 12 { group } else { 0 });
                    gui.set_manage_proton(page == 13 && group == 1);
                    gui.set_system_group(group);
                    gui.set_gaming_group(group);
                    gui.set_confirming(confirming);
                    gui.set_notice_en(if confirming { "Preview" } else { "" }.into());
                    gui.set_notice_zh(if confirming { "预览" } else { "" }.into());
                    let mut pixels = vec![Rgb8Pixel::default(); width * height];
                    window.request_redraw();
                    assert!(window.draw_if_needed(|renderer| {
                        renderer.render(&mut pixels, width);
                    }));
                    // Content touching the outer edge indicates a layout overflow.
                    let background = pixels[0];
                    let same = |p: &Rgb8Pixel| {
                        (p.r, p.g, p.b) == (background.r, background.g, background.b)
                    };
                    assert!(
                        pixels.chunks_exact(width).all(|row| same(&row[width - 1]))
                            && pixels[width * (height - 1)..].iter().all(same),
                        "edge clipped on page {page}, group {group}, confirming={confirming}, {width}x{height}, {theme}, header {}, first right/bottom pixels {:?}/{:?}",
                        gui.get_drag_height(),
                        pixels
                            .chunks_exact(width)
                            .position(|row| !same(&row[width - 1])),
                        pixels[width * (height - 1)..].iter().position(|p| !same(p))
                    );
                    if page == 0 {
                        refreshed.set(false);
                        let position = if gui.get_sidebar() {
                            slint::LogicalPosition::new(90., height as f32 - 45.)
                        } else {
                            slint::LogicalPosition::new(width as f32 - 32., 65.)
                        };
                        let button = PointerEventButton::Left;
                        window.dispatch_event(WindowEvent::PointerPressed { position, button });
                        window.dispatch_event(WindowEvent::PointerReleased { position, button });
                        assert!(
                            refreshed.get(),
                            "Refresh unreachable at {width}x{height}, {theme}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn bundled_font_renders_chinese_device_text_without_a_display() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        if set_platform(Box::new(Headless(window.clone()))).is_err() {
            panic!("could not initialize test software renderer");
        }
        let gui = menus::create().unwrap();
        gui.set_english(false);
        apply_theme(&gui, steamdeck_toolbox::preferences::Theme::default());
        gui.show().unwrap();
        const WIDTH: usize = 930;
        const HEIGHT: usize = 610;
        window.set_size(PhysicalSize::new(WIDTH as u32, HEIGHT as u32));
        let render = |label: &str| {
            gui.set_device_label(label.into());
            window.request_redraw();
            let mut pixels = vec![Rgb8Pixel::default(); WIDTH * HEIGHT];
            assert!(window.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, WIDTH);
            }));
            pixels
        };
        let blank = render("");
        let chinese = render("正在读取设备");
        let ink = blank
            .iter()
            .zip(chinese.iter())
            .filter(|(a, b)| {
                a.r.abs_diff(b.r) > 60 || a.g.abs_diff(b.g) > 60 || a.b.abs_diff(b.b) > 60
            })
            .count();
        assert!(ink >= 105, "Chinese device name changed only {ink} pixels");
    }
}
