//! Drive the real Slint controls and preview parser, without a display server.
//! Default fixtures disable execution. The explicit worker test below runs in a
//! subprocess with an isolated HOME, XDG directories and no external commands.
use super::{CatalogRow, Toolbox, apply_theme, executor, history, menus};
use slint::{
    ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize, Rgb8Pixel, SharedString,
    VecModel,
    platform::{
        self, Key, Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};
use std::rc::Rc;

type Event = Box<dyn FnOnce() + Send>;
struct Proxy(std::sync::mpsc::Sender<Event>);

impl platform::EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        Ok(())
    }

    fn invoke_from_event_loop(&self, event: Event) -> Result<(), slint::EventLoopError> {
        self.0
            .send(event)
            .map_err(|_| slint::EventLoopError::EventLoopTerminated)
    }
}

struct Screen(
    Rc<MinimalSoftwareWindow>,
    Option<std::sync::mpsc::Sender<Event>>,
);

impl Platform for Screen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn platform::EventLoopProxy>> {
        Some(Box::new(Proxy(self.1.clone()?)))
    }
}

struct Deck {
    app: Toolbox,
    window: Rc<MinimalSoftwareWindow>,
    pixels: Vec<Rgb8Pixel>,
    width: usize,
}

impl Deck {
    fn new(width: usize, height: usize, english: bool) -> Self {
        Self::with_events(width, height, english, None)
    }

    fn with_events(
        width: usize,
        height: usize,
        english: bool,
        events: Option<std::sync::mpsc::Sender<Event>>,
    ) -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let allow_worker = events.is_some();
        platform::set_platform(Box::new(Screen(window.clone(), events))).unwrap();
        let app = menus::create().unwrap();
        executor::bind(&app, Default::default(), Default::default());
        // Replace the worker entry points before anything can be activated.
        if !allow_worker {
            app.on_confirm(|| panic!("must not execute a preview"));
        }
        app.on_online_search(|_, _| panic!("must not contact Flathub"));
        app.on_fetch_proton(|| panic!("must not fetch releases"));
        app.on_measure(|_, _| panic!("must not scan a library"));
        let weak = app.as_weak();
        app.on_load(move |page| weak.upgrade().unwrap().set_page(page));
        app.set_steam_deck(true);
        app.set_device_label("Steam Deck".into());
        app.set_english(english);
        apply_theme(&app, Default::default());
        app.show().unwrap();
        window.set_size(PhysicalSize::new(width as u32, height as u32));
        window.dispatch_event(WindowEvent::WindowActiveChanged(true));
        Self {
            app,
            window,
            width,
            pixels: vec![Rgb8Pixel::default(); width * height],
        }
    }

    fn draw(&mut self) {
        platform::update_timers_and_animations();
        self.window.request_redraw();
        assert!(self.window.draw_if_needed(|renderer| {
            renderer.render(&mut self.pixels, self.width);
        }));
    }

    fn click(&mut self, x: u32, y: u32) {
        self.draw();
        let position = LogicalPosition::new(x as f32, y as f32);
        let button = PointerEventButton::Left;
        self.window
            .dispatch_event(WindowEvent::PointerMoved { position });
        self.window
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        self.window
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        self.draw();
    }

    fn key(&mut self, text: impl Into<SharedString>) {
        let text = text.into();
        self.window
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.window
            .dispatch_event(WindowEvent::KeyReleased { text });
        self.draw();
    }
}

fn follow_backup(mut deck: Deck, tasks: (u32, u32), done_x: u32, open_x: u32) {
    // Neither search nor Done alone is sufficient to put the backup first.
    let history = r#"[
        {"op":"catalog-install","at":3,"system":false,"success":true,"cancel_requested":false},
        {"op":"shader-backup","at":2,"system":false,"success":false,"cancel_requested":false},
        {"op":"shader-backup","at":1,"system":false,"success":true,"cancel_requested":false}
    ]"#;
    history::show(&deck.app, Ok(serde_json::from_str(history).unwrap()));
    deck.app
        .on_preview(|_, _, _| panic!("opening history must never replay a task"));
    deck.click(tasks.0, tasks.1);
    assert_eq!(deck.app.get_page(), 11);
    deck.click(260, 96);
    deck.key("ShAdEr");
    deck.click(done_x, 96);
    assert_eq!(deck.app.get_task_query(), "ShAdEr");
    assert_eq!(deck.app.get_task_filter(), 2);
    deck.click(open_x, 183);
    assert_eq!(deck.app.get_page(), 10);
    deck.key(Key::Escape);
    assert_eq!(deck.app.get_page(), 11);
    assert_eq!(deck.app.get_task_query(), "ShAdEr");
    assert_eq!(deck.app.get_task_filter(), 2);
    deck.key(Key::Escape);
    assert_eq!(deck.app.get_task_query(), "");
    assert_eq!(deck.app.get_task_filter(), 0);
    deck.key(Key::Escape);
    assert_eq!(deck.app.get_page(), 0);
}

#[test]
fn tasks_in_default_deck_window() {
    // Open the task center from the latest-task card on Home.
    follow_backup(Deck::new(1096, 664, false), (425, 600), 825, 981);
}

#[test]
fn tasks_in_maximized_deck_window() {
    // The full-screen sidebar stays available on the Deck.
    follow_backup(Deck::new(1280, 800, true), (85, 460), 956, 1140);
}

#[test]
fn navigation_arrows_move_focus_without_loading_until_enter() {
    let mut deck = Deck::new(1096, 664, false);
    deck.click(85, 105); // Focus Home
    deck.key(Key::DownArrow);
    assert_eq!(deck.app.get_page(), 0);
    deck.key(Key::Return);
    assert_eq!(deck.app.get_page(), 14);
    deck.key(Key::DownArrow);
    assert_eq!(deck.app.get_page(), 14);
    deck.key(Key::Return);
    assert_eq!(deck.app.get_page(), 15);
}

fn directory_window() -> Deck {
    let deck = Deck::new(1096, 664, false);
    deck.app
        .on_preview(|_, _, _| panic!("opening a form must not request a preview"));
    let weak = deck.app.as_weak();
    deck.app.on_load(move |index| {
        let app = weak.upgrade().unwrap();
        app.set_page(index);
        if app.get_directory_open() {
            app.set_busy(true);
            super::refresh::Refresh::default().start(&app);
        }
    });
    deck
}

#[test]
fn top_and_side_navigation_open_the_same_five_sections_without_an_operation() {
    let mut deck = directory_window();
    for (width, height, compact) in [(1096, 664, false), (560, 320, true)] {
        deck.window.set_size(PhysicalSize::new(width, height));
        deck.width = width as usize;
        deck.pixels
            .resize((width * height) as usize, Rgb8Pixel::default());
        for en in [false, true] {
            deck.app.set_english(en);
            for section in 14..=18 {
                let index = section as u32 - 13;
                let (x, y) = if compact {
                    (44 + index * 65, 65)
                } else {
                    (85, 107 + index * 59)
                };
                deck.click(x, y);
                assert_eq!(deck.app.get_page(), section, "{width}, {en}");
                assert!(deck.app.get_features().row_count() > 0);
                assert!(!deck.app.get_busy() && !deck.app.get_inventory_pending());
                assert!(!deck.app.get_confirming() && !deck.app.get_operation_running());
            }
        }
    }
}

#[test]
fn feature_links_return_to_search_without_replaying_or_bypassing_confirmation() {
    let mut deck = directory_window();
    deck.app.invoke_load(14);
    deck.draw();
    deck.app.set_expanded_group("grp_boot".into());
    deck.app.set_feature_query("  WATT   卸载  ".into());
    deck.draw();
    let entries = deck.app.get_features();
    assert_eq!(entries.row_count(), 1);
    let row = entries.row_data(0).unwrap();
    assert_eq!(row.key, "watt_toolkit_uninstall");
    deck.app.set_confirming(true);
    deck.app.invoke_open_feature(row.clone());
    assert_eq!(deck.app.get_page(), 14);
    deck.app.set_confirming(false);
    deck.app.set_operation_running(true);
    deck.app.invoke_open_feature(row.clone());
    assert_eq!(deck.app.get_page(), 14);
    deck.app.set_operation_running(false);
    deck.app.invoke_open_feature(row);
    deck.draw();
    assert_eq!(
        (
            deck.app.get_page(),
            deck.app.get_software_tab(),
            deck.app.get_initial_choice()
        ),
        (12, 3, 2)
    );
    assert_eq!(deck.app.get_current_category(), 17);
    deck.app.set_english(true);
    deck.draw();
    assert!(deck.app.get_from_directory());
    deck.key(Key::Escape);
    assert_eq!(deck.app.get_page(), 14);
    assert_eq!(deck.app.get_features().row_count(), 1);
    assert_eq!(deck.app.get_expanded_group(), "grp_boot");
    deck.key(Key::Escape);
    assert_eq!(deck.app.get_feature_query(), "");
    let boot = deck
        .app
        .get_features()
        .iter()
        .find(|e| e.key == "fix_boot")
        .unwrap();
    assert!(!boot.available);
    deck.app.invoke_open_feature(boot);
    assert_eq!(deck.app.get_page(), 14);
    deck.key(Key::Escape);
    assert_eq!(deck.app.get_expanded_group(), "");
    deck.key(Key::Escape);
    assert_eq!(deck.app.get_page(), 0);
}

#[test]
fn nested_pointer_path_requests_the_selected_action_only_after_review_click() {
    use std::cell::Cell;
    let mut deck = directory_window();
    deck.draw();
    deck.click(85, 345);
    assert_eq!(deck.app.get_page(), 17);
    deck.click(450, 309);
    assert_eq!(deck.app.get_expanded_group(), "grp_watt");
    deck.click(450, 416); // Trust certificate: disabled
    assert_eq!(deck.app.get_page(), 17);
    deck.click(450, 470);
    assert_eq!(deck.app.get_feature().key, "watt_toolkit_uninstall");
    assert_eq!(deck.app.get_page(), 12);
    deck.app.set_english(true);
    deck.draw();
    let called = Rc::new(Cell::new(0));
    let reviewed = called.clone();
    deck.app.on_preview(move |op, system, target| {
        assert_eq!(op, "watt-remove");
        assert!(!system && target.is_empty());
        reviewed.set(reviewed.get() + 1);
    });
    deck.click(1015, 118);
    assert_eq!(called.get(), 1);
    deck.key(Key::Escape);
    assert_eq!(deck.app.get_page(), 17);
    assert_eq!(deck.app.get_expanded_group(), "grp_watt");
    assert_eq!(called.get(), 1);
}

#[test]
fn hidden_selection_requires_review_before_install_preview() {
    let mut deck = Deck::new(1096, 664, false);
    deck.app.set_catalog_user_known(true);
    deck.app.set_catalog_system_known(true);
    let row = |id: &str, system| CatalogRow {
        id: id.into(),
        system,
        ..Default::default()
    };
    deck.app.set_catalog_rows(ModelRc::new(VecModel::from(vec![
        row("com.tencent.WeChat", false),
        row("com.qq.QQ", true),
        row("com.wps.Office", false),
    ])));
    deck.click(84, 285); // Software Installation
    assert_eq!(deck.app.get_page(), 16);
    deck.click(450, 309); // Install Flatpak apps
    assert_eq!(deck.app.get_page(), 12);
    deck.click(1032, 92); // Select apps
    for y in [154, 221, 287] {
        deck.click(1020, y);
    }
    deck.click(460, 92);
    deck.key("wps");
    deck.click(1010, 616); // Show all selected, not a preview yet
    assert!(!deck.app.get_confirming());
    deck.click(1010, 616);
    assert!(deck.app.get_confirming());
    let plan = deck.app.get_notice_en();
    for expected in ["current user", "com.tencent.WeChat", "com.wps.Office"] {
        assert!(plan.contains(expected), "{plan}");
    }
    assert!(!plan.contains("com.qq.QQ"), "{plan}");
    deck.key(Key::Escape);
    assert!(!deck.app.get_confirming());
}

#[cfg(target_arch = "x86_64")]
#[test]
fn offline_proton_reviews_only_the_chosen_client_and_absolute_path() {
    use steamdeck_toolbox::proton::ReleaseFamily;
    let mut deck = Deck::new(1096, 664, true);
    deck.app.set_native_available(true);
    deck.app.set_flatpak_available(true);
    deck.click(85, 165); // System Optimization
    assert_eq!(deck.app.get_page(), 14);
    deck.click(450, 470); // Compatibility layers
    assert_eq!(deck.app.get_page(), 13);
    deck.click(860, 177); // Flatpak Steam
    assert_eq!(deck.app.get_steam_client(), "flatpak");
    deck.click(961, 348); // Local archive
    let (tag, file) = ReleaseFamily::Ge.pinned_archive().unwrap();
    deck.click(500, 435); // Absolute path input
    deck.key(file);
    assert_eq!(deck.app.get_release_tag(), file);
    deck.click(642, 620); // Relative path must not open a preview
    assert!(!deck.app.get_confirming());
    deck.click(1035, 435); // Clear, refocus path
    assert_eq!(deck.app.get_release_tag(), "");
    let path = format!("/offline bundle/{file}");
    deck.key(path.as_str());
    assert_eq!(deck.app.get_release_tag(), path.as_str());
    deck.click(642, 620);
    assert!(deck.app.get_confirming());
    let plan = deck.app.get_notice_en();
    for expected in [tag, "Flatpak Steam", "SHA-256", &path] {
        assert!(plan.contains(expected), "{plan}");
    }
    deck.key(Key::Escape);
    assert!(!deck.app.get_confirming());
    assert_eq!(deck.app.get_release_tag(), path.as_str());
}

#[test]
fn non_applying_reviews_identify_the_real_effect() {
    let deck = Deck::new(1096, 664, true);
    if !steamdeck_toolbox::system::BuildArchitecture::current().allows_platform_tools() {
        return;
    }
    for (op, target, button) in [
        ("vendor-guide", "anydesk", "Open guide"),
        ("game-install", "lossless", "Continue in Steam"),
        ("game-install", "epic", "Install"),
        ("game-guide", "decky", "Open guide"),
        ("hosts-steam-draft", "", "Save draft only"),
        ("zram-export", "balanced", "Save draft only"),
        ("asklink-stage", "", "Stage only"),
        ("asklink-verify", "", "Check"),
        ("epic-export-installer", "", "Export only"),
    ] {
        deck.app.invoke_preview(op.into(), false, target.into());
        assert!(
            deck.app.get_confirming(),
            "{op}: {}",
            deck.app.get_notice_en()
        );
        assert_eq!(deck.app.get_accept_en(), button, "{op}");
        assert_ne!(deck.app.get_task_title_en(), op);
        deck.app.invoke_reject();
        assert!(!deck.app.get_confirming());
    }
    deck.app.invoke_preview(
        "clover-settings-apply".into(),
        false,
        "/missing|draft".into(),
    );
    assert!(!deck.app.get_confirming());
    assert!(deck.app.get_notice_en().contains("No changes made"));
}

#[test]
fn confirmed_desktop_worker_writes_only_after_review() {
    use std::{env, fs, path::PathBuf, process::Command, sync::mpsc, time::Duration};
    if unsafe { libc::geteuid() } == 0 {
        // A desktop login is required; never bypass the regular-user gate.
        return;
    }
    let Some(root) = env::var_os("TOOLBOX_TEST_DESKTOP_HOME") else {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "deck_flow::confirmed_desktop_worker_writes_only_after_review",
                "--nocapture",
            ])
            .env("TOOLBOX_TEST_DESKTOP_HOME", &home)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_STATE_HOME", home.join(".local/state"))
            .env("PATH", home.join("empty-bin"))
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        assert!(home.join(".config/steamos-toolbox/preferences").is_file());
        return;
    };
    let home = PathBuf::from(root);
    assert!(home.starts_with(env::temp_dir().canonicalize().unwrap()));
    assert!(fs::read_dir(&home).unwrap().next().is_none());
    assert_eq!(env::var_os("HOME").unwrap(), home.as_os_str());
    for (key, path) in [
        ("XDG_CONFIG_HOME", ".config"),
        ("XDG_DATA_HOME", ".local/share"),
        ("XDG_STATE_HOME", ".local/state"),
    ] {
        assert_eq!(env::var_os(key).unwrap(), home.join(path).as_os_str());
    }
    let source = home.join(".config/steamdeck_toolbox/config.json");
    let prefs = home.join(".config/steamos-toolbox/preferences");
    let log = home.join(".local/state/steamos-toolbox/activity.json");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, br#"{"language":"en","theme":"system"}"#).unwrap();
    let (tx, rx) = mpsc::channel();
    let mut deck = Deck::with_events(1096, 664, false, Some(tx));
    deck.app.set_page(12);
    deck.app.set_software_tab(3);
    let review = |deck: &Deck, op: &str| {
        deck.app.invoke_preview(op.into(), false, "".into());
        assert!(deck.app.get_confirming(), "{op}");
        assert!(!deck.app.get_busy());
    };
    let confirm = |deck: &mut Deck| {
        deck.click(380, 508);
        assert!(deck.app.get_operation_running());
        // A repeated click or callback must never dispatch the same task twice.
        deck.app.invoke_confirm();
        rx.recv_timeout(Duration::from_secs(8))
            .expect("completion event")();
        assert!(!deck.app.get_operation_running() && !deck.app.get_busy());
        assert!(deck.app.get_task_result());
    };
    review(&deck, "toolbox-import-preferences");
    assert!(!prefs.exists() && !log.exists());
    deck.click(750, 508);
    deck.app.invoke_confirm();
    assert!(!deck.app.get_confirming() && !deck.app.get_operation_running());
    assert!(!prefs.exists() && !log.exists());
    review(&deck, "toolbox-import-preferences");
    // Changing a form while the immutable request is pending cannot redirect it.
    deck.app
        .invoke_preview("toolbox-register-icons".into(), false, "".into());
    confirm(&mut deck);
    let original = fs::read_to_string(&prefs).unwrap();
    assert!(original.contains("language=en"));
    assert!(deck.app.get_english());
    assert_eq!(deck.app.get_language_index(), 1);
    assert_eq!(history::load().unwrap().len(), 1);
    fs::write(&source, br#"{"language":"zh"}"#).unwrap();
    review(&deck, "toolbox-import-preferences");
    confirm(&mut deck);
    assert!(deck.app.get_notice_en().starts_with("Not completed"));
    assert_eq!(fs::read_to_string(prefs).unwrap(), original);
    assert!(deck.app.get_english());
    review(&deck, "toolbox-register-icons");
    confirm(&mut deck);
    assert!(
        home.join(".local/share/applications/org.steamos_toolbox.Toolbox.desktop")
            .is_file(),
        "{}",
        deck.app.get_notice_en()
    );
    assert!(
        home.join(".local/share/applications/org.steamos_toolbox.CloverSettings.desktop")
            .is_file()
    );
    // The ordinary Action::execute path is also tested, not just desktop
    // migration. A shortcut is a real, local write with no external process.
    let desktop = home.join("Desktop");
    fs::create_dir(&desktop).unwrap();
    let shortcut = desktop.join("org.steamos_toolbox.Toolbox.desktop");
    review(&deck, "toolbox-desktop-shortcut");
    assert!(!shortcut.exists());
    confirm(&mut deck);
    assert!(
        fs::read_to_string(shortcut)
            .unwrap()
            .contains("Name=SteamOS Toolbox")
    );
    if steamdeck_toolbox::system::BuildArchitecture::current().allows_platform_tools() {
        let active = desktop.join("Deck工具箱.desktop");
        let parked = desktop.join(".steamos-toolbox-legacy-Deck工具箱.desktop.bak");
        let data = format!(
            "[Desktop Entry]\nType=Application\nName=Deck工具箱\nExec=/usr/bin/python3 \"{}/steamdeck_gui.py\"\nIcon=input-gamepad-symbolic\nTerminal=false\nStartupNotify=true\nCategories=Utility;\n",
            home.display()
        );
        fs::write(&active, &data).unwrap();
        review(&deck, "toolbox-legacy-park");
        assert!(active.exists() && !parked.exists());
        confirm(&mut deck);
        assert!(
            !active.exists() && parked.exists(),
            "{}",
            deck.app.get_notice_en()
        );
        review(&deck, "toolbox-legacy-restore");
        confirm(&mut deck);
        assert_eq!(fs::read_to_string(active).unwrap(), data);
        assert!(!parked.exists());
        assert_eq!(history::load().unwrap().len(), 6);
    }
    assert!(
        !fs::read_to_string(log)
            .unwrap()
            .contains(&home.to_string_lossy().to_string())
    );
}

#[test]
fn system_actions_require_authorized_context_and_never_run_from_a_blocked_review() {
    let deck = Deck::new(1096, 664, true);
    let app = &deck.app;
    executor::bind(app, Default::default(), Default::default());
    app.invoke_preview("admin-hosts-clean".into(), true, "".into());
    assert!(!app.get_confirming());
    app.set_page(4);
    app.set_system_group(0);
    app.invoke_preview("admin-zram-set".into(), true, "custom".into());
    assert!(!app.get_confirming());
    app.invoke_preview("admin-zram-set".into(), false, "balanced".into());
    assert!(!app.get_confirming());
    if !steamdeck_toolbox::system::BuildArchitecture::current().allows_platform_tools() {
        return;
    }
    app.invoke_preview("admin-zram-set".into(), true, "balanced".into());
    assert!(app.get_confirming());
    assert!(app.get_notice_en().contains("4 GiB"));
    if steamdeck_toolbox::system::inspect().host_os != steamdeck_toolbox::system::HostOs::SteamOs {
        assert!(app.get_blocked());
        app.invoke_confirm();
        assert!(!app.get_operation_running() && !app.get_task_result());
    }
    app.invoke_reject();
    assert!(!app.get_confirming());
}

#[test]
fn hardware_reviews_require_matching_capabilities_and_current_device() {
    let deck = Deck::new(1096, 664, true);
    let app = &deck.app;
    let check = |op: &str, target: &str, allowed: bool| {
        app.invoke_preview(op.into(), false, target.into());
        assert_eq!(app.get_confirming(), allowed, "{op} {target}");
        if allowed {
            app.invoke_reject();
        } else {
            assert!(app.get_notice_en().contains("No changes made"));
        }
    };
    let x86 = steamdeck_toolbox::system::BuildArchitecture::current().allows_platform_tools();
    app.set_page(8);
    check("deck-calibrate-sticks", "", false);
    app.set_calibrate_sticks(true);
    check("deck-calibrate-sticks", "", x86);
    check("deck-calibrate-triggers", "", false);
    app.set_steam_deck(false);
    check("deck-calibrate-sticks", "", false);

    app.set_page(5);
    app.set_gaming_group(3);
    check("decky-service-start", "", false);
    app.set_decky_service_supported(true);
    check("decky-service-start", "", x86);
    app.set_gaming_group(2);
    check("decky-service-start", "", false);

    app.set_page(4);
    app.set_system_group(0);
    check("zram-pause", "zram0", false);
    app.set_swap_devices(ModelRc::new(VecModel::from(vec![super::CommandChoice {
        op: "zram-pause".into(),
        target: "zram0".into(),
        ..Default::default()
    }])));
    check("zram-pause", "zram0", x86);
    check("zram-pause", "zram1", false);
    check("zram-resume", "zram0", false);
    app.set_limited_architecture(true);
    check("zram-pause", "zram0", false);
}
