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

#[test]
fn disk_swap_requires_fixed_bounded_sizes_and_explicit_system_authorization() {
    let tool = env!("CARGO_BIN_EXE_steamos-toolbox-admin");
    let run = |args: &[&str]| Command::new(tool).args(args).output().unwrap();
    for args in [
        &["swap", "prepare", "1g"][..],
        &["swap", "arm"],
        &["swap", "rollback"],
    ] {
        let output = run(args);
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("No changes made."));
    }
    for args in [
        &["swap", "prepare", "80g", "--apply"][..],
        &["swap", "prepare", "/tmp/file", "--apply"],
        &["swap", "arm", "--root", "/tmp/etc", "--apply"],
    ] {
        assert!(!run(args).status.success());
    }
    if unsafe { libc::geteuid() } != 0 {
        let unprivileged = run(&["swap", "prepare", "1g", "--apply"]);
        assert!(!unprivileged.status.success());
        assert!(String::from_utf8_lossy(&unprivileged.stderr).contains("Only an administrator"));
    }
}

#[test]
fn hosts_cleanup_previews_and_rejects_custom_paths_or_unprivileged_apply() {
    let tool = env!("CARGO_BIN_EXE_steamos-toolbox-admin");
    let run = |args: &[&str]| Command::new(tool).args(args).output().unwrap();
    for op in ["clean", "rollback"] {
        let output = run(&["hosts", op]);
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("No changes made."));
    }
    assert!(
        !run(&["hosts", "clean", "/tmp/hosts", "--apply"])
            .status
            .success()
    );
    if unsafe { libc::geteuid() } != 0 {
        let output = run(&["hosts", "clean", "--apply"]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Only an administrator"));
    }
}

#[test]
fn initial_zram_previews_fixed_profiles_without_reading_live_devices() {
    let bin = env!("CARGO_BIN_EXE_steamos-toolbox-admin");
    let run = |args: &[&str]| Command::new(bin).args(args).output().unwrap();
    let out = run(&["zram", "bootstrap", "conservative", "--print-config"]);
    assert!(out.status.success());
    let config = String::from_utf8(out.stdout).unwrap();
    assert!(config.contains("Initial configuration"));
    assert!(config.contains("max-zram-size = 2048"));
    assert!(
        !run(&["zram", "bootstrap", "/tmp/zram", "--apply"])
            .status
            .success()
    );
    if unsafe { libc::geteuid() } != 0 {
        let out = run(&["zram", "bootstrap", "balanced", "--apply"]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("Only an administrator"));
    }
}

#[test]
fn dedicated_btrfs_swap_previews_and_rejects_extra_arguments() {
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_steamos-toolbox-admin"))
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&["swap", "prepare-btrfs", "1g"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("single-device Btrfs volume"));
    assert!(!run(&["swap", "prepare-btrfs", "3g"]).status.success());
    assert!(
        !run(&["swap", "prepare-btrfs", "1g", "/tmp/other"])
            .status
            .success()
    );
}

#[test]
fn clover_order_admin_previews_only_fixed_existing_variables() {
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_steamos-toolbox-admin"))
            .args(args)
            .output()
            .unwrap()
    };
    let plan = run(&["clover-order", "first", "/esp"]);
    assert!(plan.status.success());
    let text = String::from_utf8_lossy(&plan.stdout);
    assert!(
        text.contains("BootOrder")
            && text.contains("BootNext")
            && text.contains("No changes made.")
    );
    assert!(run(&["clover-order", "rollback"]).status.success());
    assert_eq!(
        run(&["clover-order", "first", "/tmp/anything"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        run(&["clover-order", "rollback", "BootNext", "--apply"])
            .status
            .code(),
        Some(2)
    );
    if unsafe { libc::geteuid() } != 0 {
        let result = run(&["clover-order", "first", "/esp", "--apply"]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Only an administrator"));
    }
}

#[test]
fn cryo_style_memory_profile_and_16g_previews_do_not_apply_settings() {
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_steamos-toolbox-admin"))
            .args(args)
            .output()
            .unwrap()
    };
    let config = run(&["cryo-memory", "stage", "--print-config"]);
    assert!(config.status.success());
    let text = String::from_utf8_lossy(&config.stdout);
    assert!(text.contains("vm.swappiness=1") && text.contains("vm.dirty_ratio=50"));
    assert!(run(&["cryo-memory", "stage"]).status.success());
    assert!(run(&["cryo-memory", "rollback"]).status.success());
    assert!(
        !run(&["cryo-memory", "stage", "/etc/other.conf"])
            .status
            .success()
    );
    assert!(
        !run(&["cryo-memory", "rollback", "--print-config"])
            .status
            .success()
    );
    for command in ["prepare", "prepare-btrfs"] {
        let plan = run(&["swap", command, "16g"]);
        assert!(plan.status.success());
        assert!(String::from_utf8_lossy(&plan.stdout).contains("16 GiB"));
    }
}

#[test]
fn decky_legacy_park_is_an_explicit_account_scoped_preview() {
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_steamos-toolbox-admin"))
            .args(args)
            .output()
            .unwrap()
    };
    let ok = run(&["decky-legacy", "park", "deck"]);
    assert!(ok.status.success());
    assert!(String::from_utf8_lossy(&ok.stdout).contains("No changes made."));
    for args in [
        &["decky-legacy", "park", "/home/deck"][..],
        &["decky-legacy", "park", "--apply"][..],
        &["decky-legacy", "restore", "deck"][..],
    ] {
        assert_eq!(run(args).status.code(), Some(2));
    }
}

#[test]
fn memory_reset_has_no_custom_root_and_requires_admin_for_apply() {
    let tool = env!("CARGO_BIN_EXE_steamos-toolbox-admin");
    let run = |args: &[&str]| Command::new(tool).args(args).output().unwrap();
    let preview = run(&["memory", "reset-next-boot"]);
    let text = if preview.status.success() {
        &preview.stdout
    } else {
        &preview.stderr
    };
    assert!(String::from_utf8_lossy(text).contains("No changes made."));
    for invalid in [
        &[
            "memory",
            "reset-next-boot",
            "--root",
            "/tmp/other",
            "--apply",
        ][..],
        &["memory", "clear-active-swap", "--apply"],
        &["memory", "reset-next-boot", "--apply", "--apply"],
    ] {
        assert_eq!(run(invalid).status.code(), Some(2));
    }
    if unsafe { libc::geteuid() } != 0 {
        let refused = run(&["memory", "reset-next-boot", "--apply"]);
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("Only an administrator"));
    }
}

#[test]
fn watt_legacy_anchor_requires_a_fixed_location_and_explicit_file_digest() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox-admin"))
            .args(args)
            .output()
            .unwrap()
    };
    let hash = "a".repeat(64);
    let preview = run(&["watt-legacy-anchor", "park", &hash]);
    assert!(preview.status.success());
    let output = String::from_utf8_lossy(&preview.stdout);
    assert!(
        output.contains("/etc/ca-certificates/trust-source/anchors/SteamTools.Certificate.crt")
    );
    assert!(output.lines().any(|line| line == "No changes made."));
    for args in [
        &["watt-legacy-anchor", "park", "/tmp/file", "--apply"][..],
        &["watt-legacy-anchor", "trust", &hash, "--apply"],
        &[
            "watt-legacy-anchor",
            "park",
            &hash,
            "--root",
            "/tmp/test",
            "--apply",
        ],
    ] {
        assert!(!run(args).status.success());
    }
    if unsafe { libc::geteuid() } != 0 {
        let out = run(&["watt-legacy-anchor", "park", &hash, "--apply"]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Administrator privileges required.")
        );
    }
}

#[test]
fn decky_system_only_accepts_known_actions_and_local_names() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox-admin"))
            .args(args)
            .output()
            .unwrap()
    };
    for op in ["install", "update", "rollback", "remove", "restore"] {
        let preview = run(&["decky-system", op, "player"]);
        assert!(preview.status.success());
        assert!(String::from_utf8_lossy(&preview.stdout).contains("No changes made"));
        for account in ["root", "../deck", "--apply", "x\nUser=root", "0"] {
            assert_eq!(run(&["decky-system", op, account]).status.code(), Some(2));
        }
    }
    assert_eq!(
        run(&["decky-system", "start", "player"]).status.code(),
        Some(2)
    );
}

#[test]
fn desktop_admin_protocol_is_a_standalone_read_only_probe() {
    let bin = env!("CARGO_BIN_EXE_steamos-toolbox-admin");
    let probe = Command::new(bin)
        .arg("--desktop-admin-protocol")
        .output()
        .unwrap();
    assert!(probe.status.success() && probe.stderr.is_empty());
    assert_eq!(probe.stdout, b"steamos-toolbox-desktop-admin/1\n");
    for extra in ["--version", "hosts", "--help"] {
        let invalid = Command::new(bin)
            .args(["--desktop-admin-protocol", extra])
            .output()
            .unwrap();
        assert!(!invalid.status.success() && invalid.stdout.is_empty());
    }
}
