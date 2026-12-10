use std::process::Command;

#[test]
fn system_zram_cli_previews_known_profiles_and_rejects_paths_or_unknown_options() {
    let tool = env!("CARGO_BIN_EXE_steamos-toolbox-admin");
    let run = |args: &[&str]| Command::new(tool).args(args).output().unwrap();
    let preview = run(&["zram", "set", "balanced"]);
    assert!(preview.status.success());
    assert!(String::from_utf8_lossy(&preview.stdout).contains("No changes made."));
    let config = run(&["zram", "set", "conservative", "--print-config"]);
    assert!(config.status.success());
    let text = String::from_utf8_lossy(&config.stdout);
    assert!(text.contains("max-zram-size = 2048") && text.contains("zram-fraction = 0.5"));
    assert!(!text.contains("swap-priority"));
    assert!(!text.contains("compression-algorithm"));
    assert!(
        !run(&["zram", "set", "/etc/passwd", "--apply"])
            .status
            .success()
    );
    assert!(
        !run(&["zram", "rollback", "--root", "/tmp/example", "--apply"])
            .status
            .success()
    );
    assert!(!run(&["zram", "restore", "--print-config"]).status.success());
    if unsafe { libc::geteuid() } != 0 {
        let refusal = run(&["zram", "set", "balanced", "--apply"]);
        assert!(!refusal.status.success());
        assert!(String::from_utf8_lossy(&refusal.stderr).contains("Only an administrator"));
    }
}
