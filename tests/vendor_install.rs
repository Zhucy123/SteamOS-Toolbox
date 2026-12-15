//! Exercise the production CLI against private temporary homes. No installer
//! scripts, remote clients, system package tools or remote sessions are run.
#![cfg(target_arch = "x86_64")]

use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::Path,
    process::Command,
};

const STORE: &str = ".local/share/steamos-toolbox";
const APPLICATIONS: &str = ".local/share/applications";
const ENTRY: &str = "org.steamos_toolbox.AskLink.desktop";

#[test]
fn watt_desktop_actions_refuse_targets_missing_installations_and_system_scope() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    for op in ["watt-desktop-shortcut", "watt-desktop-remove"] {
        assert!(run(home, &[op], true).contains("No changes made."));
        run(home, &[op, "--system"], false);
        run(home, &[op, "/tmp/not-a-target"], false);
        run(home, &[op, "--apply"], false);
    }
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);
}

#[test]
#[ignore = "requires TOOLBOX_TEST_WATT_ARCHIVE; no network, launch, proxy or certificate operations"]
fn watt_verified_desktop_shortcut_routes_through_toolbox_and_removes_only_the_exact_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let package = std::env::var("TOOLBOX_TEST_WATT_ARCHIVE").unwrap();
    let create = ["watt-desktop-shortcut", "--apply"];
    let remove = ["watt-desktop-remove", "--apply"];
    let config = home.join(".config");
    let desktop = home.join("My Desktop");
    fs::create_dir(&config).unwrap();
    fs::create_dir(&desktop).unwrap();
    fs::write(
        config.join("user-dirs.dirs"),
        "XDG_DESKTOP_DIR=\"$HOME/My Desktop\"\n",
    )
    .unwrap();
    let legacy = desktop.join("Watt_Toolkit.desktop");
    fs::write(&legacy, "legacy").unwrap();
    let entry = desktop.join("org.steamos_toolbox.WattToolkit.desktop");
    run(home, &["watt-install", &package, "--apply"], true);
    let app = home.join(STORE).join("watt/active");
    let icon = app.join("Icons/Watt-Toolkit.png");
    let original = fs::read(&icon).unwrap();
    fs::write(&icon, vec![0; original.len()]).unwrap();
    run(home, &create, false);
    assert!(!entry.exists());
    fs::write(&icon, original).unwrap();
    run(home, &create, true);
    assert_eq!(entry.metadata().unwrap().mode() & 0o7777, 0o700);
    let text = fs::read_to_string(&entry).unwrap();
    let exe = Path::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
        .canonicalize()
        .unwrap();
    assert!(text.contains(&format!(
        "Exec=\"{}\" --action watt-launch --apply\n",
        exe.display()
    )));
    assert!(text.contains(&format!("Icon={}\n", icon.display())));
    assert!(!text.contains("Steam++.sh") && !text.contains("://"));
    run(home, &create, false);
    fs::write(&entry, "foreign").unwrap();
    run(home, &remove, false);
    assert_eq!(fs::read(&entry).unwrap(), b"foreign");
    fs::write(&entry, &text).unwrap();
    let alias = desktop.join("private");
    fs::hard_link(&entry, &alias).unwrap();
    run(home, &remove, false);
    fs::remove_file(&alias).unwrap();
    run(home, &remove, true);
    assert!(!entry.exists() && app.join("Steam++").is_file());
    symlink(&legacy, &entry).unwrap();
    run(home, &create, false);
    run(home, &remove, false);
    assert!(entry.is_symlink());
    assert_eq!(fs::read(&legacy).unwrap(), b"legacy");
    assert_eq!(fs::read_dir(desktop).unwrap().count(), 2);
    assert!(!home.join(STORE).join("watt/profile").exists());
}

fn cli(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"));
    command
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .arg("--action");
    command
}

fn run(home: &Path, args: &[&str], success: bool) -> String {
    let output = cli(home).args(args).output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.success(), success, "{args:?}: {text}");
    text
}

#[test]
fn asklink_plans_are_user_only_and_never_contact_a_publisher_or_write_files() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    for op in ["asklink-setup", "asklink-uninstall", "asklink-reinstall"] {
        let plan = run(home, &[op], true);
        assert!(plan.contains("No changes made."));
        run(home, &[op, "--system"], false);
        run(home, &[op, "https://example.invalid/remote.deb"], false);
        run(home, &[op, "package.deb"], false);
        if op == "asklink-setup" {
            assert!(
                plan.contains("https://dl.asklink.com/download/linux/AskLink-4.4.2.6-x86_64.deb")
            );
            assert!(plan.contains("SHA-256") && plan.contains("menu entry"));
            let offline = run(home, &[op, "/local/AskLink package.deb"], true);
            assert!(
                offline.contains("/local/AskLink package.deb") && !offline.contains("https://")
            );
            run(home, &[op, "/local/AskLink\npackage.deb"], false);
        } else {
            run(home, &[op, "/local/AskLink.deb"], false);
            run(home, &[op, "--apply"], false);
        }
    }
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);
}

#[test]
fn asklink_invalid_package_or_unmanaged_destination_never_creates_a_launcher() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let package = home.join("AskLink.deb");
    fs::write(&package, b"not the pinned build").unwrap();
    let args = ["asklink-setup", package.to_str().unwrap(), "--apply"];
    run(home, &args, false);
    assert!(!home.join(".local").exists());
    let link = home.join("link.deb");
    symlink(&package, &link).unwrap();
    run(
        home,
        &["asklink-setup", link.to_str().unwrap(), "--apply"],
        false,
    );
    let custom = cli(home)
        .args(args)
        .env("XDG_DATA_HOME", home.join("custom"))
        .output()
        .unwrap();
    assert!(!custom.status.success() && !home.join("custom").exists());
    assert!(String::from_utf8_lossy(&custom.stderr).contains("XDG"));
    let foreign = home.join("foreign");
    fs::create_dir(&foreign).unwrap();
    fs::create_dir_all(home.join(".local/share")).unwrap();
    symlink(&foreign, home.join(APPLICATIONS)).unwrap();
    run(home, &args, false);
    assert_eq!(fs::read_dir(foreign).unwrap().count(), 0);
    assert!(!home.join(STORE).exists());
}

#[test]
#[ignore = "requires TOOLBOX_ASKLINK_PACKAGE; only verifies the exact publisher archive offline"]
fn asklink_checked_setup_uninstall_and_reinstall_preserve_settings_and_undo_menu_failures() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("Deck User");
    fs::create_dir(&home).unwrap();
    let home = &home;
    let package = std::env::var("TOOLBOX_ASKLINK_PACKAGE").unwrap();
    assert!(Path::new(&package).is_absolute());
    let setup = ["asklink-setup", &package, "--apply"];
    let uninstall = ["asklink-uninstall", "--apply"];
    let reinstall = ["asklink-reinstall", "--apply"];
    let settings = home.join(".config/AskLink/settings");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, b"preserve my settings").unwrap();
    let store = home.join(STORE);
    let stage = store.join("asklink-4.4.2.6");
    let parked = store.join(".asklink-4.4.2.6-parked");
    let apps = home.join(APPLICATIONS);
    let menu = apps.join(ENTRY);
    fs::create_dir_all(&apps).unwrap();
    fs::write(&menu, b"not ours").unwrap();
    run(home, &setup, false);
    assert_eq!(fs::read(&menu).unwrap(), b"not ours");
    assert!(!store.exists());
    fs::remove_file(&menu).unwrap();
    // Fail the second rename after a successful extraction, without modifying
    // the application directory or leaving a staged copy presented as installed.
    fs::set_permissions(&apps, fs::Permissions::from_mode(0o500)).unwrap();
    run(home, &setup, false);
    assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
    assert!(!menu.exists());
    fs::set_permissions(&apps, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(run(home, &setup, true).contains("SHA-256 OK"));
    let executable = stage.join("AskLink");
    let app_id = executable.metadata().unwrap().ino();
    assert_eq!(executable.metadata().unwrap().mode() & 0o7777, 0o700);
    assert_eq!(menu.metadata().unwrap().mode() & 0o7777, 0o600);
    assert_eq!(
        format!("{:x}", Sha256::digest(fs::read(&executable).unwrap())),
        "457c6e074429acae039f720591144b583b11d823061f43e9aeb67c1138058ee4"
    );
    let text = fs::read_to_string(&menu).unwrap();
    assert_eq!(
        text.lines()
            .filter(|line| line.starts_with("Exec="))
            .collect::<Vec<_>>(),
        [format!("Exec=\"{}\"", executable.display())]
    );
    assert!(
        text.lines()
            .any(|line| line == format!("Path={}", stage.display()))
    );
    assert!(!text.contains("://"));
    run(home, &setup, false);
    run(home, &reinstall, false);
    fs::write(&menu, "unmanaged").unwrap();
    run(home, &uninstall, false);
    assert_eq!(fs::read_to_string(&menu).unwrap(), "unmanaged");
    assert!(stage.exists() && !parked.exists());
    fs::write(&menu, &text).unwrap();
    fs::set_permissions(&apps, fs::Permissions::from_mode(0o500)).unwrap();
    run(home, &uninstall, false);
    fs::set_permissions(&apps, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(fs::read_to_string(&menu).unwrap(), text);
    assert!(stage.exists() && !parked.exists());
    assert!(run(home, &uninstall, true).contains("asklink-reinstall"));
    assert!(!stage.exists() && !menu.exists());
    assert_eq!(parked.join("AskLink").metadata().unwrap().ino(), app_id);
    run(home, &uninstall, false);
    run(home, &setup, false);
    symlink(&settings, &menu).unwrap();
    run(home, &reinstall, false);
    assert!(menu.is_symlink() && !stage.exists() && parked.exists());
    fs::remove_file(&menu).unwrap();
    fs::set_permissions(&apps, fs::Permissions::from_mode(0o500)).unwrap();
    run(home, &reinstall, false);
    fs::set_permissions(&apps, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(parked.exists() && !stage.exists() && !menu.exists());
    assert!(run(home, &reinstall, true).contains("SHA-256 OK"));
    assert_eq!(fs::read_to_string(&menu).unwrap(), text);
    assert_eq!(executable.metadata().unwrap().ino(), app_id);
    assert!(!parked.exists());
    assert_eq!(fs::read_dir(&store).unwrap().count(), 1);
    assert_eq!(fs::read(&settings).unwrap(), b"preserve my settings");
    assert!(!home.join(".config/autostart").exists());
    assert!(!home.join(".config/systemd").exists());
    assert_eq!(fs::read_dir(stage).unwrap().count(), 3);
}
