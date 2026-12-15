//! Exercise the same typed action used by the desktop without touching a real
//! home, an installed service, or the process environment of other tests.
use std::{
    env, fs, os::unix::fs::MetadataExt, path::PathBuf, process::Command, sync::atomic::AtomicBool,
};
use steamdeck_toolbox::{
    actions::Action, clover::valid_decky_state_id, flatpak::Scope, system::BuildArchitecture,
};

#[test]
fn decky_desktop_operations_are_typed_and_do_not_expand_cli_scope() {
    let id = "decky-state-Ab12C";
    for (op, target) in [
        ("decky-state-backup", ""),
        ("decky-state-rehearse", id),
        ("decky-state-restore", "decky-state-Ab12C:settings"),
        ("decky-state-park", "decky-state-Ab12C:data"),
        ("decky-state-reapply", "decky-state-Ab12C:data"),
    ] {
        let action = Action::parse_desktop(op, Scope::User, target).unwrap();
        assert!(action.allowed_on(BuildArchitecture::X86_64));
        assert!(!action.allowed_on(BuildArchitecture::Aarch64));
        assert!(!action.can_cancel());
        assert!(Action::parse_desktop(op, Scope::System, target).is_err());
        assert!(Action::parse(op, Scope::User, target).is_err());
        for en in [false, true] {
            let plan = action.plan(en);
            if !target.is_empty() {
                assert!(plan.contains(id));
            }
            if let Some((_, group)) = target.split_once(':') {
                assert!(plan.contains(&format!("~/homebrew/{group}")));
            }
        }
    }
    for (op, target) in [
        ("decky-state-backup", id),
        ("decky-state-rehearse", "/tmp/decky-state-Ab12C"),
        ("decky-state-rehearse", "decky-state-rehearsal-Ab12C"),
        ("decky-state-restore", "decky-state-Ab12C:plugins"),
        ("decky-state-park", "decky-state-Ab12C:data:settings"),
        ("decky-state-reapply", "decky-state-Ab12C:../data"),
        ("decky-state-restore", "decky-state-Ab12C:settings\n"),
        ("decky-state-erase", id),
    ] {
        assert!(Action::parse_desktop(op, Scope::User, target).is_err());
    }
    // Unrelated standard operations still use the shared parser.
    let normal = Action::parse("update", Scope::User, "").unwrap();
    let desktop = Action::parse_desktop("update", Scope::User, "").unwrap();
    assert_eq!(normal.plan(true), desktop.plan(true));
}

#[test]
fn desktop_data_copy_rehearses_privately_and_refuses_unmanaged_restore() {
    if unsafe { libc::geteuid() } == 0 || !BuildArchitecture::current().allows_platform_tools() {
        return;
    }
    if env::var_os("TOOLBOX_DECKY_ISOLATED").is_none() {
        let home = tempfile::Builder::new()
            .prefix("toolbox-decky-home-")
            .tempdir()
            .unwrap();
        let child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "desktop_data_copy_rehearses_privately_and_refuses_unmanaged_restore",
                "--nocapture",
            ])
            .env_clear()
            .env("TOOLBOX_DECKY_ISOLATED", "1")
            .env("HOME", home.path())
            .env("PATH", home.path())
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .current_dir(home.path())
            .output()
            .unwrap();
        assert!(child.status.success(), "{child:?}");
        assert!(home.path().join("homebrew/settings/prefs").is_file());
        return;
    }
    let home = env::current_dir().unwrap();
    assert_eq!(
        home,
        PathBuf::from(env::var_os("HOME").unwrap())
            .canonicalize()
            .unwrap()
    );
    assert!(
        home.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("toolbox-decky-home-")
    );
    assert_eq!(fs::read_dir(&home).unwrap().count(), 0);
    let live = home.join("homebrew");
    for item in ["settings/prefs", "data/score", "plugins/skip"] {
        let p = live.join(item);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, item).unwrap();
    }
    let parse = |op: &str, target: &str| Action::parse_desktop(op, Scope::User, target).unwrap();
    let execute = |action: &Action| {
        action
            .execute(&AtomicBool::new(false))
            .map(|p| PathBuf::from(p.unwrap()))
    };
    let backup = parse("decky-state-backup", "");
    let _preview = backup.plan(false);
    let drafts = home.join(".steamos-toolbox-drafts");
    assert!(!drafts.exists());
    let saved = execute(&backup).unwrap();
    assert_eq!(saved.parent().unwrap(), drafts);
    assert_eq!(fs::metadata(&saved).unwrap().mode() & 0o077, 0);
    let id = saved.file_name().unwrap().to_str().unwrap();
    assert!(valid_decky_state_id(id));
    fs::write(live.join("data/score"), b"new live data").unwrap();
    let rehearse = parse("decky-state-rehearse", id);
    let copy = execute(&rehearse).unwrap();
    assert_ne!(copy, saved);
    assert!(!valid_decky_state_id(
        copy.file_name().unwrap().to_str().unwrap()
    ));
    for tree in [&copy, &saved] {
        let payload = tree.join("DeckyState");
        for item in ["settings/prefs", "data/score"] {
            assert_eq!(fs::read_to_string(payload.join(item)).unwrap(), item);
        }
        assert!(!payload.join("plugins").exists());
    }
    // There is no receipt for a stopped managed service. Not even a missing
    // destination may be populated, and none of the user's live files change.
    fs::rename(live.join("settings"), home.join("original-settings")).unwrap();
    for op in [
        "decky-state-restore",
        "decky-state-park",
        "decky-state-reapply",
    ] {
        assert!(execute(&parse(op, &format!("{id}:settings"))).is_err());
        assert!(!live.join("settings").exists());
    }
    fs::rename(home.join("original-settings"), live.join("settings")).unwrap();
    fs::write(saved.join("DeckyState/data/score"), b"tampered").unwrap();
    assert!(execute(&rehearse).is_err());
    assert_eq!(fs::read_dir(&drafts).unwrap().count(), 2);
    assert_eq!(fs::read(live.join("data/score")).unwrap(), b"new live data");
    assert_eq!(
        fs::read(live.join("plugins/skip")).unwrap(),
        b"plugins/skip"
    );
}
