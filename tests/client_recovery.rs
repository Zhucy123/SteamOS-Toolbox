#![cfg(target_arch = "x86_64")]

use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn invoke(home: &Path, args: &[&str], in_gamescope: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"));
    command
        .env_clear()
        .env("PATH", home)
        .env("HOME", home)
        .arg("--action")
        .args(args);
    if in_gamescope {
        command.env("XDG_CURRENT_DESKTOP", "gamescope");
    }
    command.output().unwrap()
}

#[test]
fn confirmed_client_recovery_moves_and_restores_real_files() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let live = home.join(".local/share/Steam/config/htmlcache");
    let recovery = home.join(".steamos-toolbox-recovery");
    fs::create_dir_all(&live).unwrap();
    fs::write(live.join("web"), "original").unwrap();
    let preview = invoke(home, &["steam-cache-reset"], false);
    assert!(preview.status.success());
    let plan = String::from_utf8(preview.stdout).unwrap();
    assert!(plan.contains("No changes made") && plan.contains("config/htmlcache"));
    for args in [
        ["steam-cache-reset", "--system", "--apply"],
        ["steam-cache-reset", "/not-an-option", "--apply"],
        ["gamescope-reset-flatpak", "--user", "--apply"],
        ["steam-cache-reset", "--apply", "--apply"],
    ] {
        assert_eq!(invoke(home, &args, false).status.code(), Some(2));
    }
    let reset = ["steam-cache-reset", "--user", "--apply"];
    assert!(!invoke(home, &reset, true).status.success());
    assert!(!recovery.exists());
    assert_eq!(fs::read_to_string(live.join("web")).unwrap(), "original");

    let applied = invoke(home, &reset, false);
    let error = String::from_utf8_lossy(&applied.stderr);
    if !applied.status.success()
        && (error.contains("Close Steam and running games")
            || error.contains("Cannot confirm Steam and Gamescope are closed: Permission denied")
            || (unsafe { libc::geteuid() } == 0 && error.contains("not root")))
    {
        // Running cargo test on a live gaming desktop or in root CI must
        // exercise the refusal, not require disabling the session guard.
        assert!(live.is_dir());
        assert!(!recovery.exists());
        return;
    }
    assert!(applied.status.success(), "{error}");
    assert!(String::from_utf8_lossy(&applied.stdout).contains("Moved 1"));
    assert!(!live.exists());
    let backup = recovery.join("steam-cache/html/web");
    assert_eq!(fs::read_to_string(&backup).unwrap(), "original");
    let restore = invoke(home, &["steam-cache-restore", "--apply"], false);
    assert!(
        restore.status.success(),
        "{}",
        String::from_utf8_lossy(&restore.stderr)
    );
    assert!(!backup.exists());
    assert_eq!(fs::read_to_string(live.join("web")).unwrap(), "original");
    assert!(
        !invoke(home, &["steam-cache-restore", "--apply"], false)
            .status
            .success()
    );
}
