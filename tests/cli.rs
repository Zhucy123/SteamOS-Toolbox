use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

fn run(args: &[&str], home: &PathBuf) -> String {
    let result = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
        .args(args)
        .env("HOME", home)
        .env("PATH", home)
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn desktop_binary_also_supports_read_only_inspection_without_flatpak() {
    let home = std::env::temp_dir().join(format!(
        "steamdeck-toolbox-cli-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let cache = home.join(".local/share/Steam/steamapps/shadercache/42");
    fs::create_dir_all(&cache).unwrap();
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(home.clone());
    fs::write(cache.join("sample"), [0u8; 2048]).unwrap();

    let system = run(&["--inspect", "system", "--en"], &home);
    assert!(system.contains("Operating system:"));
    assert!(system.contains("Compatibility:"));
    assert!(system.contains("Device family:"));
    assert!(run(&["--inspect", "flatpak", "--en"], &home).contains("Flatpak is not installed"));
    let report = run(&["--inspect", "caches", "--en"], &home);
    assert!(report.contains("Shader cache: 2.0 KiB"), "{report}");
    assert_eq!(fs::metadata(cache.join("sample")).unwrap().len(), 2048);
}

#[test]
fn flatpak_plan_does_not_execute_and_apply_uses_exact_scope() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let program = home.path().join("flatpak");
    let log = home.path().join("calls");
    fs::write(
        &program,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$HOME/calls\"\n",
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let run_action = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(["--action", "uninstall", "org.mozilla.firefox", "--system"])
            .args(extra)
            .env("PATH", home.path())
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    assert!(run_action(&[]).status.success());
    assert!(!log.exists());
    let result = run_action(&["--apply"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        fs::read_to_string(log).unwrap(),
        "--system\nuninstall\n--noninteractive\n--app\norg.mozilla.firefox\n"
    );
}

#[test]
fn gaming_platform_actions_use_fixed_arguments_and_never_use_system_scope() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let log = home.path().join("calls");
    let fake = home.path().join("flatpak");
    fs::write(
        &fake,
        "#!/bin/sh\n[ \"$1\" != list ] || exit 0\n{ printf '[call]\\n'; printf '%s\\n' \"$@\"; } >> \"$HOME/calls\"\n",
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("PATH", home.path())
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    assert!(invoke(&["--inspect", "gaming", "--en"]).status.success());
    assert!(
        invoke(&["--action", "game-install", "epic"])
            .status
            .success()
    );
    assert!(
        !invoke(&["--action", "game-install", "epic", "--system", "--apply"])
            .status
            .success()
    );
    assert!(
        !invoke(&["--action", "game-install", "decky", "--apply"])
            .status
            .success()
    );
    assert!(!log.exists());
    assert!(
        invoke(&["--action", "game-install", "epic", "--apply"])
            .status
            .success()
    );
    let calls = fs::read_to_string(&log).unwrap();
    assert_eq!(
        calls,
        "[call]\n--user\nremote-add\n--noninteractive\n--if-not-exists\nflathub\nhttps://dl.flathub.org/repo/flathub.flatpakrepo\n[call]\n--user\ninstall\n--noninteractive\n--app\nflathub\ncom.heroicgameslauncher.hgl\n"
    );
    assert!(
        invoke(&["--action", "game-launch", "battlenet", "--apply"])
            .status
            .success()
    );
    assert!(
        fs::read_to_string(&log)
            .unwrap()
            .ends_with("[call]\nrun\nnet.lutris.Lutris\n")
    );
}

#[test]
fn zram_export_previews_and_cannot_overwrite_user_data() {
    let home = tempfile::tempdir().unwrap();
    let dest = home
        .path()
        .join(".steamos-toolbox-drafts/zram-balanced.conf");
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    let output = call(&["--action", "zram-export", "balanced"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("min(ram / 2, 4096)"));
    assert!(!dest.exists());
    assert!(
        !call(&["--action", "zram-export", "balanced", "--system", "--apply"])
            .status
            .success()
    );
    assert!(!dest.exists());
    let actual = call(&["--action", "zram-export", "balanced", "--apply"]);
    if unsafe { libc::geteuid() } == 0 {
        assert!(!actual.status.success());
        assert!(!dest.exists());
        return;
    }
    assert!(
        actual.status.success(),
        "{}",
        String::from_utf8_lossy(&actual.stderr)
    );
    assert!(fs::read_to_string(&dest).unwrap().contains("[zram0]"));
    fs::write(&dest, "my own draft").unwrap();
    assert!(
        !call(&["--action", "zram-export", "balanced", "--apply"])
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(dest).unwrap(), "my own draft");
}

#[test]
fn advanced_counts_mounted_ntfs_partitions_from_the_same_inventory_as_the_picker() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let lsblk = home.path().join("lsblk");
    fs::write(&lsblk, r#"#!/bin/sh
echo '{"blockdevices":[
 {"name":"sdb1","type":"part","fstype":"ntfs","label":"Game","uuid":"1234567890ABCDEF","mountpoint":"/media/Game","fsavail":2147483648},
 {"name":"sdc1","type":"part","fstype":"ntfs","uuid":"1234567890ABC111","mountpoint":null},
 {"name":"sdd1","type":"part","fstype":"exfat","uuid":"1111-2222","mountpoint":"/media/Other"}
]}'
"#).unwrap();
    fs::set_permissions(&lsblk, fs::Permissions::from_mode(0o755)).unwrap();
    let report = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
        .args(["--inspect", "advanced", "--en"])
        .env("HOME", home.path())
        .env("PATH", home.path())
        .output()
        .unwrap();
    assert!(report.status.success());
    let text = String::from_utf8(report.stdout).unwrap();
    assert!(text.contains("Game (sdb1)"));
    assert!(text.contains("2.0 GiB free"));
    assert!(text.contains("Mounted NTFS filesystems: 1"), "{text}");
    assert!(text.contains("sdc1 · 1234567890ABC111"));
    assert!(!text.contains("sdd1"));
}

#[test]
fn ntfs_preview_uses_read_only_target_and_rejects_arbitrary_rollback_paths() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let lsblk = home.path().join("lsblk");
    fs::write(&lsblk, r#"#!/bin/sh
printf '%s\n' '{"blockdevices":[{"name":"sdb1","type":"part","fstype":"ntfs","uuid":"1000000000000001","mountpoint":null}]}'
"#).unwrap();
    fs::set_permissions(&lsblk, fs::Permissions::from_mode(0o755)).unwrap();
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    let report = call(&["--inspect", "advanced", "--en"]);
    assert!(String::from_utf8_lossy(&report.stdout).contains("sdb1 · 1000000000000001"));
    let plan = call(&["--action", "ntfs-draft", "1000000000000001"]);
    assert!(plan.status.success());
    assert!(String::from_utf8_lossy(&plan.stdout).contains("ntfs3 ro,nofail"));
    assert!(
        !call(&["--action", "ntfs-rollback", "../../etc", "--apply"])
            .status
            .success()
    );
    assert!(
        !call(&[
            "--action",
            "ntfs-draft",
            "1000000000000001",
            "--system",
            "--apply"
        ])
        .status
        .success()
    );
    assert!(!home.path().join(".steamos-toolbox-drafts").exists());
}

#[test]
fn clover_rehearses_only_verified_private_files() {
    use sha2::{Digest, Sha512};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(".steamos-toolbox-drafts");
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let b = root.join("clover-fixture");
    fs::DirBuilder::new().mode(0o700).create(&b).unwrap();
    let fixtures = [b"demo loader".as_slice(), b"<plist/>".as_slice()];
    fs::write(b.join("CLOVERX64.efi"), fixtures[0]).unwrap();
    fs::write(b.join("config.plist"), fixtures[1]).unwrap();
    fs::write(
        b.join("checks.json"),
        serde_json::json!({"files":fixtures.map(|x| format!("{:x}",Sha512::digest(x)))})
            .to_string(),
    )
    .unwrap();
    fs::set_permissions(&b, fs::Permissions::from_mode(0o700)).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    assert!(
        invoke(&["--action", "clover-backup", "/esp"])
            .status
            .success()
    );
    assert!(
        !invoke(&["--action", "clover-backup", "/tmp/elsewhere", "--apply"])
            .status
            .success()
    );
    let r = invoke(&["--action", "clover-rehearse", "clover-fixture", "--apply"]);
    if unsafe { libc::geteuid() } == 0 {
        assert!(!r.status.success());
        return;
    }
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let recovered = fs::read_dir(root)
        .unwrap()
        .map(|x| x.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("clover-rehearsal-")
        })
        .unwrap();
    assert_eq!(
        fs::read(recovered.join("CLOVERX64.efi")).unwrap(),
        fixtures[0]
    );
    assert_eq!(
        fs::read(recovered.join("config.plist")).unwrap(),
        fixtures[1]
    );
    fs::write(b.join("config.plist"), "edited").unwrap();
    assert!(
        !invoke(&["--action", "clover-rehearse", "clover-fixture", "--apply"])
            .status
            .success()
    );
}

#[test]
fn flathub_mirror_changes_one_scope_and_reverts_on_failed_refresh() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let app = home.path().join("flatpak");
    let state = home.path().join("url");
    fs::write(&state, "https://dl.flathub.org/repo/\n").unwrap();
    fs::write(&app,r#"#!/bin/sh
case "$1" in --user) ;; *) exit 7;; esac
case "$2" in
  remotes) read -r url < "$HOME/url"; printf 'flathub\t%s\tuser\n' "$url" ;;
  remote-modify) [ "$4" = flathub ] || exit 9; case "$3" in --url=https://*) printf '%s\n' "${3#--url=}" > "$HOME/url";; *) exit 9;; esac;;
  update) [ "$3:$4:$5" = "--noninteractive:--appstream:flathub" ] || exit 9; [ ! -e "$HOME/fail" ];;
  *) exit 9;;
esac
"#).unwrap();
    fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
    let run = |key: &str, apply: bool| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"));
        c.args(["--action", "flathub-mirror", key])
            .env("HOME", home.path())
            .env("PATH", home.path());
        if apply {
            c.arg("--apply");
        }
        c.output().unwrap()
    };
    assert!(run("ustc", false).status.success());
    assert_eq!(
        fs::read_to_string(&state).unwrap().trim(),
        "https://dl.flathub.org/repo/"
    );
    assert!(run("ustc", true).status.success());
    assert_eq!(
        fs::read_to_string(&state).unwrap().trim(),
        "https://mirrors.ustc.edu.cn/flathub/"
    );
    fs::write(home.path().join("fail"), "").unwrap();
    let failed = run("official", true);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("previous URL restored"));
    assert_eq!(
        fs::read_to_string(&state).unwrap().trim(),
        "https://mirrors.ustc.edu.cn/flathub/"
    );
}

#[test]
fn decky_requires_confirmation_and_stopped_service() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let p = home.path().join("homebrew/plugins/Sample");
    fs::create_dir_all(&p).unwrap();
    fs::write(
        p.join("plugin.json"),
        r#"{"name":"Sample","author":"Upstream","flags":[]}"#,
    )
    .unwrap();
    let systemctl = home.path().join("systemctl");
    fs::write(
        &systemctl,
        "#!/bin/sh\nif [ \"$1\" = --user ]; then printf 'LoadState=not-found\\nActiveState=inactive\\n'; else printf 'LoadState=loaded\\nActiveState=active\\n'; fi\n",
    )
    .unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();
    let run = |arg: &str, opts: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"));
        c.args(["--action", "decky-plugin-remove", arg])
            .args(opts)
            .env("HOME", home.path())
            .env("PATH", home.path());
        c.output().unwrap()
    };
    assert!(run("Sample", &[]).status.success());
    assert!(p.is_dir());
    assert!(!run("../Other", &["--apply"]).status.success());
    assert!(!run("Sample", &["--apply"]).status.success());
    assert!(p.is_dir());
    if unsafe { libc::geteuid() } != 0 {
        fs::write(
            &systemctl,
            "#!/bin/sh\nif [ \"$1\" = --user ]; then printf 'LoadState=not-found\\nActiveState=inactive\\n'; else printf 'LoadState=loaded\\nActiveState=inactive\\n'; fi\n",
        )
        .unwrap();
        let result = run("Sample", &["--apply"]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(!p.exists());
        assert!(
            home.path()
                .join("homebrew/.steamos-toolbox-plugin-backups/Sample/plugin.json")
                .is_file()
        );
    }
}

#[test]
fn decky_store_preview_is_explicit_and_pinned_to_a_version() {
    let home = tempfile::tempdir().unwrap();
    let run = |arg: &str, opts: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"));
        c.args(["--action", "decky-store-install", arg])
            .args(opts)
            .env("HOME", home.path())
            .env("PATH", home.path());
        c.output().unwrap()
    };
    let preview = run("55@1.2.3#Sample", &[]);
    assert!(preview.status.success());
    assert!(String::from_utf8_lossy(&preview.stdout).contains("#55, version 1.2.3"));
    assert!(!home.path().join("homebrew").exists());
    assert!(!run("55@1.2.3#../elsewhere", &["--apply"]).status.success());
    assert!(
        !run("55@1.2.3#Sample", &["--system", "--apply"])
            .status
            .success()
    );
}

#[test]
fn decky_user_service_never_installs_from_a_preview_or_via_system_scope() {
    let home = tempfile::tempdir().unwrap();
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    let state = call(&["--inspect", "decky-user-retirement", "--en"]);
    assert!(state.status.success());
    assert!(String::from_utf8_lossy(&state.stdout).contains("Read only."));
    assert!(!home.path().join(".config").exists());
    let preview = call(&["--action", "decky-service-install"]);
    assert!(preview.status.success());
    let text = String::from_utf8_lossy(&preview.stdout);
    assert!(text.contains("user service") && text.contains("CEF local debugging"));
    for (action, expected) in [
        ("decky-service-install", "CEF local debugging"),
        ("decky-service-install-stopped", "without starting"),
        ("decky-service-activate", "enable and start"),
        ("decky-user-park", "stopped and disabled"),
        ("decky-user-restore", "without overwriting"),
    ] {
        let preview = call(&["--action", action]);
        assert!(preview.status.success());
        assert!(String::from_utf8_lossy(&preview.stdout).contains(expected));
        assert!(
            !call(&["--action", action, "--system", "--apply"])
                .status
                .success()
        );
        assert!(
            !call(&["--action", action, "extra", "--apply"])
                .status
                .success()
        );
    }
    assert!(!home.path().join("homebrew").exists());
}

#[test]
fn official_launcher_previews_are_local_state_only_and_never_system_wide() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    for vendor in ["ubisoft", "epic", "battlenet"] {
        let action = format!("{vendor}-install");
        let preview = run(&["--action", &action]);
        assert!(preview.status.success());
        assert!(String::from_utf8_lossy(&preview.stdout).contains("official Windows installer"));
        let export = format!("{vendor}-export-installer");
        let export_preview = run(&["--action", &export]);
        assert!(export_preview.status.success());
        assert!(
            String::from_utf8_lossy(&export_preview.stdout)
                .contains("without running it or requiring system Wine")
        );
        assert!(
            !run(&["--action", &export, "--system", "--apply"])
                .status
                .success()
        );
        assert!(
            !run(&["--action", &export, "arbitrary.exe"])
                .status
                .success()
        );
        assert!(
            !run(&["--action", &action, "--system", "--apply"])
                .status
                .success()
        );
        assert!(
            !run(&["--action", &action, "arbitrary.exe"])
                .status
                .success()
        );
    }
    assert!(!home.path().join(".local").exists());
}

#[test]
fn cache_cli_operates_only_on_selected_library_and_acknowledged_backup() {
    let home = tempfile::tempdir().unwrap();
    let base = home.path().join(".local/share/Steam/steamapps");
    let external = home.path().join("External card");
    let card = external.join("steamapps");
    let other = home.path().join("Not registered/steamapps");
    for lib in [&base, &card, &other] {
        std::fs::create_dir_all(lib.join("shadercache/7")).unwrap();
        std::fs::create_dir_all(lib.join("compatdata/7")).unwrap();
        std::fs::write(lib.join("shadercache/7/data"), b"shader").unwrap();
        std::fs::write(lib.join("compatdata/7/save"), b"saved").unwrap();
    }
    std::fs::write(
        base.join("libraryfolders.vdf"),
        format!(
            "\"libraryfolders\" {{ \"1\" {{ \"path\" \"{}\" }} }}",
            external.display()
        ),
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    let apply = |op: &str, target: &str| {
        let result = run(&["--action", op, target, "--apply"]);
        assert!(
            result.status.success(),
            "{op}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    let id = format!("7@{}", card.display());
    let unregistered = format!("7@{}", other.display());
    let confirm = format!("7#DELETE-SAVES@{}", card.display());
    assert!(run(&["--action", "shader-backup", &id]).status.success());
    assert!(!card.join(".steamos-toolbox-cache.lock").exists());
    assert!(
        !run(&["--action", "shader-backup", &unregistered, "--apply"])
            .status
            .success()
    );
    assert!(
        !run(&["--action", "compat-backup", &id, "--system", "--apply"])
            .status
            .success()
    );
    apply("shader-backup", &id);
    let status = run(&["--inspect", "caches", "--en"]);
    assert!(String::from_utf8_lossy(&status.stdout).contains("Parked shader caches: 7"));
    apply("shader-purge", &id);
    apply("compat-backup", &id);
    apply("compat-restore", &id);
    assert_eq!(
        std::fs::read(card.join("compatdata/7/save")).unwrap(),
        b"saved"
    );
    apply("compat-backup", &id);
    assert!(
        !run(&["--action", "compat-purge", &id, "--apply"])
            .status
            .success()
    );
    assert!(
        run(&["--action", "compat-purge", &confirm])
            .status
            .success()
    );
    assert!(card.join(".steamos-toolbox-compat-backups/7/save").exists());
    apply("compat-purge", &confirm);
    assert!(!card.join(".steamos-toolbox-compat-backups/7").exists());
    assert!(base.join("shadercache/7/data").exists() && base.join("compatdata/7/save").exists());
    assert!(other.join("shadercache/7/data").exists() && other.join("compatdata/7/save").exists());
}

#[test]
fn curated_flatpak_catalog_resolves_one_stable_candidate_and_never_retries_failed_installs() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let log = home.path().join("calls");
    let fake = home.path().join("flatpak");
    fs::write(
        &fake,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$HOME/calls"
case "$2" in
 list)
   if [ "$3" = --runtime ]; then
      addon=org.fcitx.Fcitx5.Addon.ChineseAddons
      case "$TEST_MODE" in
        complete|addon-only) printf '%s\t%s\tstable\tuser\n' "$addon" "$ARCH" ;;
        other) printf '%s\t%s\tstable\tsystem\n%s\tother\tstable\tuser\n%s\t%s\tbeta\tuser\n' "$addon" "$ARCH" "$addon" "$addon" "$ARCH" ;;
        unreadable) exit 3 ;;
        malformed) echo missing-fields ;;
      esac
      exit 0
   fi
   case "$TEST_MODE" in
     complete|other|app-only|unreadable|malformed) printf 'org.fcitx.Fcitx5\tFcitx 5\t5\tuser\n' ;;
   esac
   [ "$1" != --system ] || printf 'com.qq.weixin\tWeChat\t1.0\tsystem\n'
   ;;
 remote-ls)
   [ "$TEST_MODE" != remote-fail ] || exit 10
   if [ "$3" = --runtime ]; then
      printf 'org.fcitx.Fcitx5.Addon.ChineseAddons\tstable\n'
   else
      printf 'com.tencent.WeChat\tbeta\ncom.qq.weixin\tstable\norg.fcitx.Fcitx5\tstable\n'
      [ "$TEST_MODE" != both ] || printf 'com.tencent.WeChat\tstable\n'
   fi
   ;;
 install)
   [ "$TEST_MODE" != install-fail ] || { echo "permission denied" >&2; exit 5; }
   ;;
 *) exit 50 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let invoke = |args: &[&str], mode: &str| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("PATH", home.path())
            .env("HOME", home.path())
            .env("TEST_MODE", mode)
            .env("ARCH", std::env::consts::ARCH)
            .output()
            .unwrap()
    };
    let read_reset = || {
        let contents = fs::read_to_string(&log).unwrap();
        fs::remove_file(&log).unwrap();
        contents
    };
    let op = "--action";
    let install = "catalog-install";
    let wechat = "com.tencent.WeChat";
    assert!(invoke(&[op, install, wechat], "").status.success());
    assert!(!log.exists());

    let response = invoke(
        &[
            op,
            install,
            "com.tencent.WeChat,com.qq.weixin,org.fcitx.Fcitx5",
            "--apply",
        ],
        "",
    );
    assert!(
        response.status.success(),
        "{}",
        String::from_utf8_lossy(&response.stderr)
    );
    let calls = read_reset();
    assert!(calls.contains("--user list"));
    assert!(calls.contains("--user remote-ls --app"));
    assert!(calls.contains("--user remote-ls --runtime"));
    assert!(calls.contains("--user install --noninteractive flathub app/com.qq.weixin//stable app/org.fcitx.Fcitx5//stable runtime/org.fcitx.Fcitx5.Addon.ChineseAddons//stable"));
    assert_eq!(calls.matches(" install ").count(), 1);
    assert_eq!(calls.matches("app/com.qq.weixin").count(), 1);

    let input = &[op, install, "org.fcitx.Fcitx5", "--apply"];
    for mode in ["app-only", "other"] {
        assert!(invoke(input, mode).status.success());
        let calls = read_reset();
        assert!(calls.contains("--user list --runtime"));
        assert!(!calls.contains("--user remote-ls --app"));
        assert!(calls.contains("--user install --noninteractive flathub runtime/org.fcitx.Fcitx5.Addon.ChineseAddons//stable\n"));
    }
    assert!(invoke(input, "addon-only").status.success());
    let calls = read_reset();
    assert!(!calls.contains("remote-ls --runtime"));
    assert!(
        calls.contains("--user install --noninteractive flathub app/org.fcitx.Fcitx5//stable\n")
    );
    for mode in ["complete", "unreadable", "malformed"] {
        assert_eq!(invoke(input, mode).status.success(), mode == "complete");
        let calls = read_reset();
        assert!(!calls.contains("remote-ls") && !calls.contains(" install "));
    }

    assert!(
        invoke(&[op, install, wechat, "--system", "--apply"], "")
            .status
            .success()
    );
    let calls = read_reset();
    assert!(calls.starts_with("--system list"));
    assert!(!calls.contains("remote-ls") && !calls.contains(" install "));

    assert!(
        invoke(&[op, install, wechat, "--apply"], "both")
            .status
            .success()
    );
    let calls = read_reset();
    assert!(
        calls.contains("app/com.tencent.WeChat//stable") && !calls.contains("app/com.qq.weixin")
    );
    assert!(
        !invoke(&[op, install, wechat, "--apply"], "remote-fail")
            .status
            .success()
    );
    assert!(!read_reset().contains(" install "));
    assert!(
        !invoke(&[op, install, wechat, "--apply"], "install-fail")
            .status
            .success()
    );
    assert_eq!(read_reset().matches(" install ").count(), 1);
    assert!(
        !invoke(&[op, install, "com.google.Chrome", "--apply"], "")
            .status
            .success()
    );
    assert!(!read_reset().contains(" install "));
}

#[test]
fn remote_flatpak_lookup_is_read_only_and_install_pins_the_selected_id() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let fake = home.path().join("flatpak");
    let log = home.path().join("calls");
    fs::write(&fake, r#"#!/bin/sh
printf '%s\n' "$*" >> "$HOME/calls"
[ "$1" = --system ] || exit 1
case "$2" in
 remote-ls)
   case "$*" in
     *application,name,branch*) printf 'com.qq.weixin\tWeChat Vendor\tstable\ncom.tencent.WeChat\tWeChat Beta\tbeta\n' ;;
     *) printf 'com.qq.weixin\tstable\ncom.tencent.WeChat\tstable\n' ;;
   esac ;;
 list) printf 'com.tencent.WeChat\tWeChat\t1.0\tsystem\n';;
 install) [ "$5" = 'app/com.qq.weixin//stable' ];;
 *) exit 1;;
esac
"#).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    let query = run(&["--search-flathub", "WeChat", "--system"]);
    assert!(
        query.status.success(),
        "{}",
        String::from_utf8_lossy(&query.stderr)
    );
    let rows = String::from_utf8(query.stdout).unwrap();
    assert!(rows.contains("com.qq.weixin\tWeChat Vendor [installed]") && !rows.contains("Beta"));
    let localized = run(&["--search-flathub", "微信", "--system"]);
    assert!(localized.status.success());
    assert!(
        String::from_utf8(localized.stdout)
            .unwrap()
            .contains("com.qq.weixin\tWeChat Vendor [installed]")
    );
    assert!(!fs::read_to_string(&log).unwrap().contains(" install "));
    assert!(
        run(&["--action", "online-install", "com.qq.weixin", "--system"])
            .status
            .success()
    );
    assert!(!fs::read_to_string(&log).unwrap().contains(" install "));
    assert!(
        run(&[
            "--action",
            "online-install",
            "com.qq.weixin",
            "--system",
            "--apply"
        ])
        .status
        .success()
    );
    let calls = fs::read_to_string(&log).unwrap();
    assert!(calls.contains("--system install --noninteractive flathub app/com.qq.weixin//stable"));
    assert!(!calls.contains("install --noninteractive flathub app/com.tencent.WeChat"));
}

#[test]
fn flatpak_launch_rechecks_the_selected_scope_and_uses_the_installed_id() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let fake = home.path().join("flatpak");
    let calls = home.path().join("calls");
    let input = home.path().join("input");
    fs::write(&input, b"toolbox input\n").unwrap();
    fs::write(
        &fake,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$HOME/calls"
if [ "$2" = list ] && [ -f "$HOME/unavailable" ]; then exit 1; fi
case "$1:$2" in
  --system:list) printf 'com.qq.QQ\tQQ\t3\tsystem\n' ;;
  --user:list) printf 'com.tencent.QQ\tQQ\t2\tuser\n' ;;
  --system:run|--user:run)
    [ "$#" = 3 ] && [ ! -f "$HOME/refuse" ] || exit 1
    if read -r input; then exit 2; fi ;;
  *) exit 3 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let run = |id: &str, scope: &str, apply: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"));
        cmd.args(["--action", "flatpak-launch", id, scope])
            .stdin(fs::File::open(&input).unwrap())
            .env("HOME", home.path())
            .env("PATH", home.path());
        if apply {
            cmd.arg("--apply");
        }
        cmd.output().unwrap()
    };
    let preview = run("com.qq.QQ", "--system", false);
    assert!(preview.status.success());
    let text = String::from_utf8(preview.stdout).unwrap();
    assert!(text.contains("com.qq.QQ") && text.contains("system-wide"));
    for bad in [
        "--command=sh",
        "com.qq.QQ/extra",
        "com.qq.QQ --arg",
        "com.qq.QQ,com.tencent.QQ",
        "com.qq.QQ;foo",
    ] {
        assert!(!run(bad, "--user", true).status.success());
    }
    assert!(!calls.exists());
    // The same product in another scope must not satisfy the check.
    assert!(!run("com.qq.QQ", "--user", true).status.success());
    assert!(!run("com.tencent.QQ", "--system", true).status.success());
    assert!(run("com.qq.QQ", "--system", true).status.success());
    assert!(run("com.tencent.QQ", "--user", true).status.success());
    fs::write(home.path().join("refuse"), b"").unwrap();
    assert!(!run("com.qq.QQ", "--system", true).status.success());
    fs::write(home.path().join("unavailable"), b"").unwrap();
    assert!(!run("com.qq.QQ", "--system", true).status.success());
    let log = fs::read_to_string(calls).unwrap();
    let launched: Vec<_> = log.lines().filter(|line| line.contains(" run ")).collect();
    assert_eq!(
        launched,
        [
            "--system run com.qq.QQ",
            "--user run com.tencent.QQ",
            "--system run com.qq.QQ"
        ]
    );
}

#[test]
fn shortcut_cli_uses_user_xdg_folder_and_checks_app_scope() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let fake = home.path().join("flatpak");
    let config = home.path().join("Config");
    let desktop = home.path().join("中文 桌面");
    fs::create_dir(&config).unwrap();
    fs::create_dir(&desktop).unwrap();
    fs::write(
        config.join("user-dirs.dirs"),
        "XDG_DESKTOP_DIR=\"$HOME/中文 桌面\"\n",
    )
    .unwrap();
    fs::write(&fake, "#!/bin/sh\n[ \"$2\" = list ] || exit 4\n[ \"$1\" != --system ] || printf 'org.mozilla.firefox\\tFirefox\\t4\\tsystem\\n'\n").unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .env("XDG_CONFIG_HOME", &config)
            .output()
            .unwrap()
    };
    let id = "org.mozilla.firefox";
    let path = desktop.join("org.mozilla.firefox.toolbox-system.desktop");
    assert!(
        run(&["--action", "flatpak-shortcut", id, "--system"])
            .status
            .success()
    );
    assert!(!path.exists());
    assert!(
        !run(&["--action", "flatpak-shortcut", id, "--apply"])
            .status
            .success()
    );
    let created = run(&["--action", "flatpak-shortcut", id, "--system", "--apply"]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("Exec=/usr/bin/flatpak run --system org.mozilla.firefox\n"));
    assert!(
        !run(&["--action", "flatpak-shortcut", id, "--system", "--apply"])
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
}

#[test]
fn clover_cli_exports_checked_settings_from_private_backup_only() {
    use sha2::{Digest, Sha512};
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(".steamos-toolbox-drafts");
    let folder = root.join("clover-Testing");
    fs::create_dir_all(&folder).unwrap();
    for path in [&root, &folder] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let exe = b"MZ test";
    let config =
        b"<plist version=\"1.0\"><dict><key>Preserve</key><string>yes</string></dict></plist>";
    fs::write(folder.join("CLOVERX64.efi"), exe).unwrap();
    fs::write(folder.join("config.plist"), config).unwrap();
    let checks = serde_json::json!({"files":[format!("{:x}",Sha512::digest(exe)),format!("{:x}",Sha512::digest(config))]});
    fs::write(folder.join("checks.json"), checks.to_string()).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    for bad in ["640x400", "1280X800", "1280x800|extra", ""] {
        assert!(
            !run(&[
                "--action",
                "clover-settings-draft",
                &format!("clover-Testing|-|-|-|{bad}"),
                "--apply"
            ])
            .status
            .success()
        );
    }
    assert!(
        run(&[
            "--action",
            "clover-settings-draft",
            "clover-Testing|9|Windows|classic"
        ])
        .status
        .success()
    );
    let target = "clover-Testing|9|Windows|classic|1920x1200";
    assert!(run(&["--inspect", "clover", "--en"]).status.success());
    assert!(
        run(&["--action", "clover-settings-draft", target])
            .status
            .success()
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    assert!(
        !run(&[
            "--action",
            "clover-settings-draft",
            target,
            "--system",
            "--apply"
        ])
        .status
        .success()
    );
    let result = run(&["--action", "clover-settings-draft", target, "--apply"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let path = fs::read_dir(&root)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("clover-settings-")
        })
        .unwrap()
        .path();
    assert_eq!(
        fs::read(path.join("original-config.plist")).unwrap(),
        config
    );
    assert_eq!(fs::read(folder.join("config.plist")).unwrap(), config);
    let edited = std::fs::read_to_string(path.join("config.plist")).unwrap();
    assert!(
        edited.contains("<key>ScreenResolution</key>")
            && edited.contains("<string>1920x1200</string>")
    );
    assert!(edited.contains("<integer>9</integer>") && edited.contains("<string>yes</string>"));
    fs::write(folder.join("config.plist"), b"tampered").unwrap();
    assert!(
        !run(&["--action", "clover-settings-draft", target, "--apply"])
            .status
            .success()
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
}

#[test]
fn ntfs_live_operations_preview_without_contacting_udisks_or_changing_system() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    for op in ["ntfs-mount-ro", "ntfs-unmount", "ntfs-check", "ntfs-flags"] {
        let plan = run(&["--action", op, "0123456789ABCDEF"]);
        assert!(
            plan.status.success(),
            "{}",
            String::from_utf8_lossy(&plan.stderr)
        );
        assert!(String::from_utf8_lossy(&plan.stdout).contains("No changes made."));
        assert!(!run(&["--action", op, "/dev/sda1"]).status.success());
        assert!(
            !run(&["--action", op, "0123456789ABCDEF", "--system", "--apply"])
                .status
                .success()
        );
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn ntfs_persistent_actions_require_exact_uuid_and_explicit_system_authorization() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    for op in ["ntfs-register-ro", "ntfs-unregister"] {
        let output = run(&["--action", op, "0123456789ABCDEF"]);
        assert!(output.status.success());
        let plan = String::from_utf8(output.stdout).unwrap().to_lowercase();
        assert!(plan.contains("system authorization") && plan.contains("no changes made"));
        assert!(
            !run(&["--action", op, "UUID=0123456789ABCDEF"])
                .status
                .success()
        );
        assert!(
            !run(&["--action", op, "0123456789ABCDEF", "--system", "--apply"])
                .status
                .success()
        );
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn zram_runtime_cli_previews_without_requesting_auth_and_rejects_other_units() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    for op in ["zram-pause", "zram-resume"] {
        let preview = run(&["--action", op, "zram0"]);
        assert!(preview.status.success());
        let text = String::from_utf8_lossy(&preview.stdout);
        assert!(text.contains("No changes made") && text.contains("zram0"));
        assert!(!run(&["--action", op, "dev-sda2.swap"]).status.success());
        assert!(
            !run(&["--action", op, "zram0", "--system", "--apply"])
                .status
                .success()
        );
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn device_tools_do_not_start_vendor_commands_or_read_hosts_on_preview() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    assert!(run(&["--inspect", "device", "--en"]).status.success());
    for op in [
        "deck-calibrate-sticks",
        "deck-calibrate-triggers",
        "hosts-steam-draft",
    ] {
        let preview = run(&["--action", op]);
        assert!(preview.status.success());
        let text = String::from_utf8_lossy(&preview.stdout);
        assert!(text.contains("No changes made"));
        assert!(!run(&["--action", op, "/tmp/alternate"]).status.success());
        assert!(
            !run(&["--action", op, "--system", "--apply"])
                .status
                .success()
        );
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn proton_vendor_plans_require_family_specific_stable_tags_and_scope() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    for (install, remove, tag) in [
        ("cachy-install", "cachy-remove", "cachyos-11.0-20261015-slr"),
        ("dw-install", "dw-remove", "dwproton-11.0-18"),
    ] {
        let preview = run(&["--action", install, tag]);
        assert!(preview.status.success());
        assert!(String::from_utf8_lossy(&preview.stdout).contains("SHA-256"));
        assert!(run(&["--action", remove, tag]).status.success());
        assert!(
            !run(&["--action", install, "cachyos-11.0-20261203-nightly"])
                .status
                .success()
        );
        assert!(
            !run(&["--action", install, tag, "--system", "--apply"])
                .status
                .success()
        );
        assert!(!run(&["--action", remove, tag, "--apply"]).status.success());
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn offline_proton_preview_requires_pinned_version_and_user_scope() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    for (op, target, label) in [
        (
            "proton-offline",
            "GE-Proton11-17|/does/not/exist.tar.gz",
            "Native Steam",
        ),
        (
            "proton-offline-flatpak",
            "dwproton-11.0-18|/does/not/exist.tar.xz",
            "Flatpak Steam",
        ),
    ] {
        let preview = run(&["--action", op, target]);
        assert!(preview.status.success());
        let plan = String::from_utf8_lossy(&preview.stdout);
        assert!(
            plan.to_lowercase().contains(&label.to_lowercase())
                && plan.contains("No network access"),
            "{plan}"
        );
        assert!(
            !run(&["--action", op, target, "--system", "--apply"])
                .status
                .success()
        );
    }
    assert!(
        !run(&["--action", "proton-offline", "latest|/tmp/archive"])
            .status
            .success()
    );
    assert!(
        !run(&["--action", "proton-offline", "GE-Proton11-17|../archive"])
            .status
            .success()
    );
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn cli_removal_keeps_same_version_in_other_steam_and_requires_flatpak_installation() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let native = home.path().join(".local/share/Steam");
    let flat = home
        .path()
        .join(".var/app/com.valvesoftware.Steam/data/Steam");
    let tag = "GE-Proton11-17";
    let native_version = native.join("compatibilitytools.d").join(tag);
    let flat_version = flat.join("compatibilitytools.d").join(tag);
    for (base, version) in [(&native, &native_version), (&flat, &flat_version)] {
        std::fs::create_dir_all(base.join("steamapps")).unwrap();
        std::fs::create_dir_all(version).unwrap();
        std::fs::write(version.join(".steamos-toolbox-managed"), format!("{tag}\n")).unwrap();
    }
    let fake = home.path().join("flatpak");
    std::fs::write(
        &fake,
        r#"#!/bin/sh
[ "$1" = list ] || exit 9
if [ "$STEAM_PRESENT" = yes ]; then
  printf 'com.valvesoftware.Steam\tSteam\tstable\tuser\n'
fi
"#,
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let run = |args: &[&str], steam: &str| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .env("STEAM_PRESENT", steam)
            .output()
            .unwrap()
    };
    let preview = run(&["--action", "ge-remove-flatpak", tag], "no");
    assert!(preview.status.success());
    assert!(String::from_utf8_lossy(&preview.stdout).contains("Flatpak Steam"));
    assert!(
        !run(&["--action", "ge-remove-flatpak", tag, "--apply"], "no")
            .status
            .success()
    );
    assert!(native_version.exists() && flat_version.exists());
    let removed = run(&["--action", "ge-remove-flatpak", tag, "--apply"], "yes");
    assert!(
        removed.status.success(),
        "{}",
        String::from_utf8_lossy(&removed.stderr)
    );
    assert!(native_version.exists() && !flat_version.exists());
    let native_removed = run(&["--action", "ge-remove", tag, "--apply"], "yes");
    assert!(
        native_removed.status.success(),
        "{}",
        String::from_utf8_lossy(&native_removed.stderr)
    );
    assert!(!native_version.exists());
    assert!(
        !run(
            &["--action", "cachy-install-flatpak", "latest", "--system"],
            "yes"
        )
        .status
        .success()
    );
}

#[test]
fn lsfg_cli_installs_only_matching_signed_user_runtime_and_removes_own_deployment() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let fake = home.path().join("flatpak");
    let log = home.path().join("calls");
    let deployed = home.path().join("installed");
    fs::write(&fake, r#"#!/bin/sh
printf '%s\n' "$*" >> "$HOME/calls"
[ "$1" = --user ] || exit 5
ref=runtime/org.freedesktop.Platform.VulkanLayer.lsfgvk/x86_64/25.08
commit=70b5872a8b9d36fa8c9204aed7ea72417b187aa35af5b91066779ad3bd5627cd
case "$2" in
 info)
   case "$3" in
     --show-runtime) printf 'org.freedesktop.Platform/x86_64/25.08\n';;
     --show-origin) [ "$4" = "$ref" ] && printf 'flathub\n';;
     --show-commit) [ "$4" = "$ref" ] && printf '%s\n' "$commit";;
     *) exit 3;;
   esac ;;
 remotes) printf 'flathub\thttps://dl.flathub.org/repo/\t\n';;
 list) [ ! -f "$HOME/installed" ] || printf '%s\n' "$ref";;
 remote-info) [ "$3" = --show-commit ] && [ "$4" = flathub ] && [ "$5" = "$ref" ] && printf '%s\n' "$commit";;
 install) [ "$5" = "$ref" ] && printf yes > "$HOME/installed";;
 uninstall) [ "$4" = "$ref" ] && /bin/rm "$HOME/installed";;
 *) exit 4;;
esac
"#).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    assert!(run(&["--action", "lsfg-flatpak-install"]).status.success());
    assert!(!log.exists());
    assert!(
        !run(&["--action", "lsfg-flatpak-install", "--system", "--apply"])
            .status
            .success()
    );
    assert!(
        !run(&["--action", "lsfg-flatpak-remove", "../25.08"])
            .status
            .success()
    );
    let install = run(&["--action", "lsfg-flatpak-install", "--apply"]);
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    assert!(deployed.exists());
    let remove = run(&["--action", "lsfg-flatpak-remove", "25.08", "--apply"]);
    assert!(
        remove.status.success(),
        "{}",
        String::from_utf8_lossy(&remove.stderr)
    );
    assert!(!deployed.exists());
    let log = fs::read_to_string(log).unwrap();
    assert!(log.contains("--user install --noninteractive flathub runtime/org.freedesktop.Platform.VulkanLayer.lsfgvk/x86_64/25.08"));
    assert!(log.contains("--user uninstall --noninteractive runtime/org.freedesktop.Platform.VulkanLayer.lsfgvk/x86_64/25.08"));
}

#[test]
fn native_lsfg_actions_only_preview_private_stage_and_reject_other_inputs() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    for op in [
        "lsfg-native-install",
        "lsfg-native-remove",
        "lsfg-native-restore",
    ] {
        assert!(run(&["--action", op]).status.success());
        assert!(
            !run(&["--action", op, "https://example.org/other.tar.xz"])
                .status
                .success()
        );
        assert!(
            !run(&["--action", op, "--system", "--apply"])
                .status
                .success()
        );
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn clover_config_apply_and_rollback_preview_without_accessing_efi_or_home() {
    let home = tempfile::tempdir().unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    for action in ["clover-settings-apply", "clover-settings-rollback"] {
        assert!(
            invoke(&["--action", action, "/esp|clover-settings-Fixture"])
                .status
                .success()
        );
        for target in [
            "/tmp/esp|clover-settings-Fixture",
            "/esp|../clover-settings-Fixture",
            "/esp|clover-settings-Fixture|extra",
        ] {
            assert!(
                !invoke(&["--action", action, target, "--apply"])
                    .status
                    .success()
            );
        }
        assert!(
            !invoke(&[
                "--action",
                action,
                "/esp|clover-settings-Fixture",
                "--system"
            ])
            .status
            .success()
        );
    }
    assert!(!home.path().join(".steamos-toolbox-drafts").exists());
}

#[test]
fn watt_actions_use_the_current_user_and_do_not_touch_home_on_preview() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .env("HOME", home.path())
            .args(args)
            .output()
            .unwrap()
    };
    for action in ["watt-install", "watt-launch", "watt-remove", "watt-restore"] {
        assert!(run(&["--action", action]).status.success());
        assert!(!run(&["--action", action, "--system"]).status.success());
        assert!(!run(&["--action", action, "/tmp/foreign"]).status.success());
    }
    let plan = run(&["--action", "watt-install", "/tmp/official.tgz"]);
    assert!(plan.status.success());
    assert!(String::from_utf8_lossy(&plan.stdout).contains("/tmp/official.tgz"));
    assert!(
        !run(&["--action", "watt-launch", "/tmp/official.tgz"])
            .status
            .success()
    );
    assert!(!home.path().join(".local").exists());
}

#[test]
fn esp_raw_capture_is_an_explicit_identity_checked_preview() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .env("HOME", home.path())
            .args(args)
            .output()
            .unwrap()
    };
    let id = "7ae05710-01b7-41e5-acab-e0bdd04174a7|1357-2468";
    let preview = run(&["--action", "esp-image-capture", id]);
    assert!(preview.status.success());
    assert!(String::from_utf8_lossy(&preview.stdout).contains("No changes made."));
    assert!(
        !run(&["--action", "esp-image-capture", "/dev/sda", "--apply"])
            .status
            .success()
    );
    assert!(
        !run(&["--action", "esp-image-capture", id, "--system"])
            .status
            .success()
    );
    assert!(!home.path().join(".steamos-toolbox-drafts").exists());
}

#[test]
fn whole_esp_actions_preview_without_reading_or_writing_efi() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", tmp.path())
            .output()
            .unwrap()
    };
    for (op, target) in [
        ("clover-esp-backup", "/esp"),
        ("clover-esp-rehearse", "esp-files-AbCdEf"),
        ("clover-esp-verify", "/efi|esp-files-AbCdEf"),
    ] {
        let out = run(&["--action", op, target]);
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("No changes made."));
    }
    for (op, target) in [
        ("clover-esp-backup", "/tmp/efi"),
        ("clover-esp-rehearse", "esp-files-../../tmp"),
        ("clover-esp-verify", "/esp|clover-AbCdEf"),
    ] {
        assert!(!run(&["--action", op, target, "--apply"]).status.success());
    }
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
}

#[test]
fn clover_release_previews_without_reading_an_archive() {
    let bin = env!("CARGO_BIN_EXE_steamos-toolbox");
    let run = |args: &[&str]| Command::new(bin).args(args).output().unwrap();
    let preview = run(&[
        "--action",
        "clover-release-stage",
        "/not-existing/CLOVERX64.efi.zip",
    ]);
    assert!(preview.status.success());
    assert!(String::from_utf8_lossy(&preview.stdout).contains("No changes made."));
    assert!(
        !run(&[
            "--action",
            "clover-release-stage",
            "../CLOVERX64.efi.zip",
            "--apply"
        ])
        .status
        .success()
    );
    assert!(
        !run(&[
            "--action",
            "clover-release-verify",
            "clover-release-../outside"
        ])
        .status
        .success()
    );
}

#[test]
fn clover_install_and_rollback_preview_without_changing_boot_state() {
    let tool = env!("CARGO_BIN_EXE_steamos-toolbox");
    let run = |args: &[&str]| Command::new(tool).args(args).output().unwrap();
    for (op, target) in [
        (
            "clover-install-new",
            "/esp|clover-release-abc123|esp-files-abc123",
        ),
        ("clover-install-rollback", "/esp|clover-install-abc123"),
        (
            "clover-loader-update",
            "/esp|clover-release-abc123|esp-files-abc123",
        ),
        ("clover-loader-rollback", "/esp|clover-loader-abc123"),
    ] {
        let out = run(&["--action", op, target]);
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("No changes made."));
        assert!(
            !run(&["--action", op, target, "--system", "--apply"])
                .status
                .success()
        );
    }
    assert!(
        !run(&[
            "--action",
            "clover-install-new",
            "/esp|clover-release-abc123|no-backup",
            "--apply"
        ])
        .status
        .success()
    );
}

#[test]
fn clover_restore_missing_requires_an_explicit_mount_and_two_backup_ids() {
    let home = tempfile::tempdir().unwrap();
    let run = |target: &str, opts: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(["--action", "clover-restore-missing", target])
            .args(opts)
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    let target = "/esp|clover-Va123|esp-files-Va456";
    let result = run(target, &[]);
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("No overwrite"));
    assert!(!run(target, &["--system", "--apply"]).status.success());
    for malformed in [
        "/tmp|clover-Va123|esp-files-Va456",
        "/esp|../clover-Va123|esp-files-Va456",
        "/esp|clover-Va123",
    ] {
        assert!(!run(malformed, &[]).status.success());
    }
    let park = |target: &str, opts: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(["--action", "clover-restore-park", target])
            .args(opts)
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    let plan = park("/esp|clover-restore-Va123", &[]);
    assert!(plan.status.success());
    assert!(
        String::from_utf8_lossy(&plan.stdout).contains("may make Clover temporarily unavailable")
    );
    assert!(!park("/esp|clover-Va123", &[]).status.success());
    assert!(
        !park("/esp|clover-restore-Va123", &["--system", "--apply"])
            .status
            .success()
    );
    assert!(!home.path().join(".steamos-toolbox-drafts").exists());
}

#[test]
fn clover_inspection_reports_firmware_order_read_only_without_creating_state() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("unused-home");
    let out = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
        .args(["--inspect", "clover", "--en"])
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .contains("UEFI boot order (read-only; bootability not verified)")
    );
    assert!(!home.exists());
}

#[test]
fn clover_reorder_is_read_only_and_has_no_apply_or_path_override() {
    let temp = tempfile::tempdir().unwrap();
    let fake = temp.path().join("EFI-not-mounted");
    std::fs::create_dir(&fake).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", temp.path())
            .output()
            .unwrap()
    };
    let err = run(&["--clover-order-plan", fake.to_str().unwrap()]);
    assert!(!err.status.success());
    assert!(
        String::from_utf8_lossy(&err.stderr)
            .contains("Cannot generate a verified Clover order plan:")
    );
    assert_eq!(
        run(&["--clover-order-plan", "/esp", "--apply"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(&fake).unwrap().count(), 0);
}

#[test]
fn pinned_decky_vendor_previews_do_not_read_archives_or_allow_scope_override() {
    let temp = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", temp.path())
            .env("PATH", temp.path())
            .output()
            .unwrap()
    };
    for (id, version) in [("lsfg", "0.14.4"), ("framegen", "0.17")] {
        let target = format!("{id}@/nonexistent/unit.zip");
        let response = run(&["--action", "decky-vendor-install", &target]);
        assert!(response.status.success());
        assert!(String::from_utf8_lossy(&response.stdout).contains(version));
        assert!(
            !run(&["--action", "decky-vendor-update", &target, "--system"])
                .status
                .success()
        );
    }
    assert!(
        !run(&["--action", "decky-vendor-install", "other@/a.zip"])
            .status
            .success()
    );
    assert!(
        !run(&["--action", "decky-vendor-install", "lsfg@not-absolute.zip"])
            .status
            .success()
    );
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn lossless_steam_handoff_uses_only_the_fixed_app_and_never_mutates_libraries() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let directory = home.path();
    let opener = directory.join("xdg-open");
    fs::write(
        &opener,
        "#!/bin/sh\n[ \"$#\" = 1 ] || exit 8\nprintf '%s\\n' \"$1\" > \"$HOME/opened\"\n",
    )
    .unwrap();
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o755)).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", directory)
            .env("PATH", directory)
            .output()
            .unwrap()
    };
    let opened = directory.join("opened");
    assert!(
        run(&["--action", "game-install", "lossless"])
            .status
            .success()
    );
    assert!(!opened.exists());
    for (action, expected) in [
        ("game-install", "steam://install/993090"),
        ("game-launch", "steam://rungameid/993090"),
        (
            "game-guide",
            "https://store.steampowered.com/app/993090/Lossless_Scaling/",
        ),
    ] {
        let response = run(&["--action", action, "lossless", "--apply"]);
        assert!(response.status.success(), "{:?}", response.stderr);
        assert_eq!(fs::read_to_string(&opened).unwrap().trim(), expected);
    }
    assert!(
        !run(&[
            "--action",
            "game-install",
            "lossless",
            "--system",
            "--apply"
        ])
        .status
        .success()
    );
    assert!(
        !run(&[
            "--action",
            "game-install",
            "lossless;steam://install/1",
            "--apply"
        ])
        .status
        .success()
    );
    assert!(!directory.join(".local").exists());
}

#[test]
fn ntfs_hibernation_requires_uuid_and_does_not_mount_on_preview() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    let preview = run(&["--action", "ntfs-hibernation", "0123456789ABCDEF"]);
    assert!(preview.status.success());
    let text = String::from_utf8_lossy(&preview.stdout);
    assert!(text.contains("read-only NTFS mount") && text.contains("No changes made."));
    assert!(
        !run(&["--action", "ntfs-hibernation", "/dev/sda1"])
            .status
            .success()
    );
    assert!(
        !run(&[
            "--action",
            "ntfs-hibernation",
            "0123456789ABCDEF",
            "--system"
        ])
        .status
        .success()
    );
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn ntfs_image_rehearsal_requires_file_uuid_and_user_scope() {
    let dir = tempfile::tempdir().unwrap();
    let run = |operation: &str, target: &str, opts: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(["--action", operation, target])
            .args(opts)
            .env("HOME", dir.path())
            .output()
            .unwrap()
    };
    let target = "0123456789ABCDEF|/no/existing/image.img";
    for (operation, copy) in [
        ("ntfs-image-boot-rehearse", "primary"),
        ("ntfs-image-backup-boot-rehearse", "backup"),
    ] {
        let preview = run(operation, target, &[]);
        assert!(preview.status.success());
        let text = String::from_utf8_lossy(&preview.stdout);
        assert!(text.contains(copy) && text.contains("Does not verify hibernation"));
        assert!(
            !run(operation, target, &["--system", "--apply"])
                .status
                .success()
        );
    }
    for invalid in [
        "0123456789ABCDEF|/dev/vda.img",
        "0123456789ABCDEF|relative.img",
        "x|/tmp/input.img",
    ] {
        for operation in [
            "ntfs-image-boot-rehearse",
            "ntfs-image-backup-boot-rehearse",
        ] {
            assert!(!run(operation, invalid, &[]).status.success());
        }
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn clover_tree_replacement_and_rollback_preview_are_explicit() {
    let home = tempfile::tempdir().unwrap();
    let run = |op: &str, target: &str, extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(["--action", op, target])
            .args(extra)
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    for (op, target) in [
        ("clover-tree-replace", "/esp|clover-Abc12|esp-files-Abc12"),
        ("clover-tree-rollback", "/esp|clover-tree-Abc12"),
    ] {
        let preview = run(op, target, &[]);
        assert!(preview.status.success());
        assert!(String::from_utf8_lossy(&preview.stdout).contains("secondary ESP"));
        assert!(!run(op, target, &["--system", "--apply"]).status.success());
        assert!(!run(op, "/tmp|../untrusted", &[]).status.success());
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn krdc_never_uses_system_scope_external_hosts_or_untrusted_sources() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let program = home.path().join("flatpak");
    let calls = home.path().join("flatpak-calls");
    fs::write(
        &program,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$HOME/flatpak-calls"
case "$2" in
  remotes) printf 'flathub\t%s\t%s\n' "$REMOTE_URL" "$REMOTE_OPTIONS" ;;
  remote-info) printf '%s\n' "$PACKAGE_REF" ;;
  info) printf '%s\n' "$ORIGIN" ;;
  install|run|uninstall|update) ;;
  *) exit 9 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    const EXACT: &str = "app/org.kde.krdc/x86_64/stable";
    const OFFICIAL: &str = "https://dl.flathub.org/repo/";
    let run = |args: &[&str], remote: &str, options: &str, reference: &str, origin: &str| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("PATH", home.path())
            .env("HOME", home.path())
            .env("DISPLAY", ":KRDC-test")
            .env("REMOTE_URL", remote)
            .env("REMOTE_OPTIONS", options)
            .env("PACKAGE_REF", reference)
            .env("ORIGIN", origin)
            .output()
            .unwrap()
    };
    let good = |args: &[&str]| run(args, OFFICIAL, "", EXACT, "flathub");
    assert!(good(&["--action", "krdc-install"]).status.success());
    assert!(!calls.exists());
    for forbidden in [
        vec!["--action", "krdc-install", "--system", "--apply"],
        vec![
            "--action",
            "krdc-remove",
            "unrelated.Desktop.App",
            "--apply",
        ],
        vec!["--action", "krdc-launch", "rdp://other-machine", "--apply"],
    ] {
        assert!(!good(&forbidden).status.success());
    }
    assert!(!calls.exists());
    let install = &["--action", "krdc-install", "--apply"];
    assert!(
        !run(
            install,
            "https://alternate.invalid/repo",
            "",
            EXACT,
            "flathub"
        )
        .status
        .success()
    );
    assert!(
        !run(install, OFFICIAL, "no-gpg-verify", EXACT, "flathub")
            .status
            .success()
    );
    assert!(
        !run(
            install,
            OFFICIAL,
            "",
            "app/org.kde.krdc/x86_64/beta",
            "flathub"
        )
        .status
        .success()
    );
    assert!(
        !fs::read_to_string(&calls)
            .unwrap()
            .contains("--user install ")
    );
    let launch = &["--action", "krdc-launch", "--apply"];
    assert!(
        !run(launch, OFFICIAL, "", EXACT, "another-origin")
            .status
            .success()
    );
    assert!(!fs::read_to_string(&calls).unwrap().contains("--user run "));
    fs::remove_file(&calls).unwrap();
    for args in [install, launch, &["--action", "krdc-remove", "--apply"]] {
        let result = good(args);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let logs = fs::read_to_string(&calls).unwrap();
    let mutations: Vec<_> = logs
        .lines()
        .filter(|line| {
            [" install ", " run ", " uninstall "]
                .iter()
                .any(|token| line.contains(token))
        })
        .collect();
    assert_eq!(
        mutations,
        [
            "--user install --noninteractive flathub app/org.kde.krdc/x86_64/stable",
            "--user run app/org.kde.krdc/x86_64/stable",
            "--user uninstall --noninteractive app/org.kde.krdc/x86_64/stable",
        ]
    );
    fs::remove_file(&calls).unwrap();
    const ANY: &str = "app/com.anydesk.Anydesk/x86_64/stable";
    for op in [
        "anydesk-install",
        "anydesk-update",
        "anydesk-launch",
        "anydesk-remove",
    ] {
        assert!(good(&["--action", op]).status.success());
        assert!(
            !good(&["--action", op, "--system", "--apply"])
                .status
                .success()
        );
        assert!(!good(&["--action", op, "other", "--apply"]).status.success());
    }
    assert!(!calls.exists());
    assert!(
        !good(&["--action", "anydesk-install", "--apply"])
            .status
            .success()
    );
    assert!(
        !run(
            &["--action", "anydesk-update", "--apply"],
            OFFICIAL,
            "",
            ANY,
            "foreign"
        )
        .status
        .success()
    );
    assert!(
        !run(
            &["--action", "anydesk-update", "--apply"],
            OFFICIAL,
            "no-gpg-verify",
            ANY,
            "flathub"
        )
        .status
        .success()
    );
    for op in [
        "anydesk-install",
        "anydesk-update",
        "anydesk-launch",
        "anydesk-remove",
    ] {
        assert!(
            run(&["--action", op, "--apply"], OFFICIAL, "", ANY, "flathub")
                .status
                .success()
        );
    }
    let logs = fs::read_to_string(&calls).unwrap();
    let changes = logs
        .lines()
        .filter(|line| {
            matches!(
                line.split_whitespace().nth(1),
                Some("install" | "update" | "run" | "uninstall")
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        changes,
        [
            format!("--user install --noninteractive flathub {ANY}"),
            format!("--user update --noninteractive {ANY}"),
            format!("--user run {ANY}"),
            format!("--user uninstall --noninteractive {ANY}"),
        ]
    );
}

#[test]
fn legacy_preferences_import_is_explicit_and_does_not_replace_new_settings() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let xdg = dir.path().join("separate-xdg");
    let old = home.join(".config/steamdeck_toolbox/config.json");
    let new = xdg.join("steamos-toolbox/preferences");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    let original = br#"{"language":"system","theme":"comic","unknown":"private"}"#;
    fs::write(&old, original).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(["--import-legacy-preferences"])
            .args(args)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &xdg)
            .output()
            .unwrap()
    };
    let preview = invoke(&[]);
    assert!(preview.status.success());
    let stdout = String::from_utf8(preview.stdout).unwrap();
    assert!(stdout.contains("language=system") && stdout.contains("appearance=light"));
    assert!(!stdout.contains("private") && !xdg.exists());
    assert!(invoke(&["--apply"]).status.success());
    assert_eq!(
        fs::read_to_string(&new).unwrap(),
        "language=system\nappearance=light\n"
    );
    fs::write(&new, "language=en\nappearance=light\n").unwrap();
    assert!(!invoke(&["--apply"]).status.success());
    assert_eq!(
        fs::read_to_string(&new).unwrap(),
        "language=en\nappearance=light\n"
    );
    assert_eq!(fs::read(&old).unwrap(), original);
}

#[test]
fn watt_tls_bundle_check_never_accepts_a_path_or_apply() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .output()
            .unwrap()
    };
    for malformed in ["/tmp/test.pem".to_owned(), "A".repeat(64), "a".repeat(63)] {
        let out = run(&["--check-watt-legacy-trust", &malformed]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("certificate DER SHA-256"));
    }
    assert!(
        !run(&["--check-watt-legacy-trust", &"a".repeat(64), "--apply"])
            .status
            .success()
    );
}

#[test]
fn publisher_page_handoff_is_inert_until_confirmed_and_has_no_user_supplied_url() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let directory = home.path();
    let opener = directory.join("xdg-open");
    fs::write(
        &opener,
        "#!/bin/sh\n[ \"$#\" = 1 ] || exit 8\nprintf '%s\\n' \"$1\" >> \"$HOME/opened\"\n",
    )
    .unwrap();
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o755)).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", directory)
            .env("PATH", directory)
            .output()
            .unwrap()
    };
    let opened = directory.join("opened");
    let expected = [
        (
            "anydesk",
            "https://support.anydesk.com/supported-operating-systems",
            "Wayland",
        ),
        (
            "todesk",
            "https://docs.todesk.com/linux.html",
            "system service",
        ),
        (
            "asklink",
            "https://www.asklink.com/download/personal",
            "not been verified",
        ),
        ("uu", "https://uu.163.com/console/", "non-Deck"),
        (
            "xunyou",
            "https://www.xunyou.com/download.shtml",
            "No SteamOS installer",
        ),
        (
            "qiyou",
            "https://www.qiyou.cn/main/ljb-overview",
            "Steam Deck plugin",
        ),
        (
            "tomoon",
            "https://github.com/YukiCoco/ToMoon",
            "safe rollback",
        ),
    ];
    for (id, page, note) in expected {
        let p = run(&["--action", "vendor-guide", id]);
        assert!(p.status.success());
        let stdout = String::from_utf8(p.stdout).unwrap();
        assert!(stdout.contains(page) && stdout.contains(note));
        assert!(stdout.contains("No installation") && stdout.contains("On confirmation"));
    }
    for invalid in [
        "https://other.invalid",
        "anydesk@evil.invalid",
        "tomoon;true",
        "",
        "freedeck",
    ] {
        assert!(
            !run(&["--action", "vendor-guide", invalid, "--apply"])
                .status
                .success()
        );
    }
    assert!(
        !run(&["--action", "vendor-guide", "qiyou", "--system", "--apply"])
            .status
            .success()
    );
    assert!(!opened.exists());
    for (id, _, _) in expected {
        let out = run(&["--action", "vendor-guide", id, "--apply"]);
        if unsafe { libc::geteuid() } == 0 {
            assert!(!out.status.success());
        } else {
            assert!(out.status.success(), "{:?}", out.stderr);
        }
    }
    if unsafe { libc::geteuid() } != 0 {
        let opened = fs::read_to_string(opened).unwrap();
        assert_eq!(
            opened.lines().collect::<Vec<_>>(),
            expected.map(|(_, page, _)| page)
        );
    }
}

#[test]
fn anydesk_legacy_preview_is_user_only_and_does_not_create_files() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
    };
    for action in ["anydesk-legacy-park", "anydesk-legacy-restore"] {
        let preview = run(&["--action", action]);
        assert!(preview.status.success());
        assert!(String::from_utf8_lossy(&preview.stdout).contains("AnyDesk"));
        assert!(
            !run(&["--action", action, "--system", "--apply"])
                .status
                .success()
        );
        assert!(!run(&["--action", action, "/tmp/anydesk"]).status.success());
        assert!(!run(&["--action", action, "--apply"]).status.success());
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn asklink_controls_are_user_only_and_never_create_a_missing_stage() {
    let home = tempfile::tempdir().unwrap();
    let check = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", home.path())
            .env("PATH", home.path())
            .output()
            .unwrap()
            .status
            .success()
    };
    for op in [
        "asklink-verify",
        "asklink-park",
        "asklink-restore",
        "asklink-launch",
        "asklink-install",
        "asklink-remove",
        "asklink-purge",
    ] {
        assert!(check(&["--action", op]));
        assert!(!check(&["--action", op, "--system"]));
        assert!(!check(&["--action", op, "/tmp/example"]));
        assert!(!check(&["--action", op, "--apply"]));
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
    let real = home.path().join("unmanaged");
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, home.path().join(".local")).unwrap();
    assert!(!check(&["--action", "asklink-park", "--apply"]));
    assert_eq!(fs::read_dir(real).unwrap().count(), 0);
}

#[test]
#[ignore = "needs TOOLBOX_ASKLINK_PACKAGE, no network and no launch"]
fn asklink_offline_cli_checks_and_moves_only_the_exact_stage() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    let home = tempfile::tempdir().unwrap();
    let home = home.path().to_path_buf();
    let package = std::env::var("TOOLBOX_ASKLINK_PACKAGE").unwrap();
    assert!(std::path::Path::new(&package).is_absolute());
    let root = home.join(".local/share/steamos-toolbox");
    let staged = root.join("asklink-4.4.2.6");
    let parked = root.join(".asklink-4.4.2.6-parked");
    let refuses = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(args)
            .env("HOME", &home)
            .env("PATH", &home)
            .output()
            .unwrap();
        assert!(!result.status.success(), "{args:?}");
    };
    let stage = ["--action", "asklink-stage", &package, "--apply"];
    let verify = ["--action", "asklink-verify", "--apply"];
    let park = ["--action", "asklink-park", "--apply"];
    let restore = ["--action", "asklink-restore", "--apply"];
    run(&stage[..3], &home);
    assert!(!root.exists());
    run(&stage, &home);
    let inode = fs::metadata(&staged).unwrap().ino();
    assert!(run(&["--inspect", "manage", "--en"], &home).contains("stage present"));
    assert!(run(&verify, &home).contains("SHA-256 OK"));
    refuses(&stage);
    refuses(&restore);
    let receipt = staged.join("SOURCE.txt");
    let original = fs::read(&receipt).unwrap();
    fs::write(&receipt, vec![b'x'; original.len()]).unwrap();
    refuses(&park);
    fs::write(&receipt, original).unwrap();
    let extra = staged.join("extra");
    fs::write(&extra, b"unknown").unwrap();
    refuses(&park);
    fs::remove_file(&extra).unwrap();
    let exe = staged.join("AskLink");
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    refuses(&verify);
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let link = home.join("external");
    fs::hard_link(&exe, &link).unwrap();
    refuses(&park);
    fs::remove_file(&link).unwrap();
    fs::rename(&exe, &link).unwrap();
    symlink(&link, &exe).unwrap();
    refuses(&verify);
    fs::remove_file(&exe).unwrap();
    fs::rename(&link, &exe).unwrap();
    run(&park, &home);
    assert!(!staged.exists());
    assert!(run(&["--inspect", "manage", "--en"], &home).contains("parked"));
    run(&verify, &home);
    refuses(&park);
    refuses(&stage);
    symlink(&parked, &staged).unwrap();
    refuses(&restore);
    fs::remove_file(&staged).unwrap();
    fs::create_dir(&staged).unwrap();
    refuses(&restore);
    fs::remove_dir(&staged).unwrap();
    let skin = parked.join("SkinSources/Skin/Skin");
    let mut bytes = fs::read(&skin).unwrap();
    bytes[1] ^= 1;
    fs::write(&skin, &bytes).unwrap();
    refuses(&restore);
    assert!(!staged.exists());
    bytes[1] ^= 1;
    fs::write(&skin, &bytes).unwrap();
    run(&restore, &home);
    assert_eq!(fs::metadata(&staged).unwrap().ino(), inode);
    assert!(!parked.exists());
    assert!(!home.join(".config").exists());
    assert!(!home.join(".local/share/applications").exists());
    let install = ["--action", "asklink-install", "--apply"];
    let remove = ["--action", "asklink-remove", "--apply"];
    let purge = ["--action", "asklink-purge", "--apply"];
    let entry = home.join(".local/share/applications/org.steamos_toolbox.AskLink.desktop");
    let install_in_home = || {
        Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(install)
            .env("HOME", &home)
            .env_remove("XDG_DATA_HOME")
            .output()
            .unwrap()
    };
    assert!(install_in_home().status.success());
    let menu = fs::read_to_string(&entry).unwrap();
    assert!(menu.contains(&format!("Exec=\"{}/AskLink\"", staged.display())));
    assert!(!install_in_home().status.success());
    refuses(&park);
    refuses(&purge);
    fs::write(&entry, "foreign").unwrap();
    refuses(&remove);
    assert_eq!(fs::read_to_string(&entry).unwrap(), "foreign");
    fs::write(&entry, menu).unwrap();
    run(&remove, &home);
    assert!(!entry.exists());
    fs::write(&extra, b"unknown").unwrap();
    refuses(&purge);
    assert!(extra.exists());
    fs::remove_file(&extra).unwrap();
    run(&park, &home);
    run(&purge, &home);
    assert!(!parked.exists() && !staged.exists());
    refuses(&purge);
}

#[test]
fn offline_install_has_no_unsigned_fallback_or_implicit_apply() {
    let home = tempfile::tempdir().unwrap();
    let dest = home.path().join("absent");
    let feed = home.path().join("unsigned");
    fs::create_dir(&feed).unwrap();
    fs::write(feed.join("release.manifest"), b"unsigned").unwrap();
    for tail in [
        vec![],
        vec!["--apply"],
        vec!["--force"],
        vec!["--apply", "--apply"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .env("HOME", home.path())
            .arg("--install-release-feed")
            .arg(&feed)
            .args(["--public-key", &"00".repeat(32), "--to"])
            .arg(&dest)
            .args(tail)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(!dest.exists());
    }
}

#[test]
fn failed_or_incomplete_inventory_never_reports_a_valid_subset() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let fake = home.path().join("flatpak");
    for body in [
        "exit 1",
        "printf 'org.x.App\\tX\\t1\\tuser\\norg.y.App\\tY\\t2\\n'",
    ] {
        fs::write(&fake, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
            .args(["--inspect", "flatpak", "--en"])
            .env("PATH", home.path())
            .env("HOME", home.path())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let report = String::from_utf8(out.stdout).unwrap();
        assert!(report.contains("incomplete") && !report.contains("org.x.App"));
    }
}

#[test]
fn gaming_failure_reports_the_completed_setup_step() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let fake = home.path().join("flatpak");
    fs::write(&fake, "#!/bin/sh\n[ \"$2\" = remote-add ]\n").unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"))
        .args(["--action", "game-install", "epic", "--apply"])
        .env("PATH", home.path())
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains("Flathub setup succeeded") && error.contains("com.heroicgameslauncher.hgl")
    );
}
