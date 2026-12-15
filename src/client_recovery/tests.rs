use super::*;
use crate::{actions::Action, flatpak::Scope, system::BuildArchitecture};
use std::os::unix::fs::symlink;
use tempfile::tempdir;

fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn apply(home: &Path, op: &str) -> io::Result<String> {
    Request::parse(op).unwrap().apply(home, uid(), || Ok(()))
}

fn write(home: &Path, name: &str, data: &str) -> PathBuf {
    let file = home.join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, data).unwrap();
    file
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

fn retired(home: &Path, group: &str) -> PathBuf {
    fs::read_dir(home.join(ROOT))
        .unwrap()
        .map(|r| r.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(&format!("{group}-closed-"))
        })
        .unwrap()
}

#[test]
fn native_cache_round_trip_preserves_regenerated_data() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let untouched = [
        ".local/share/Steam/steamapps/compatdata/42/pfx/data",
        ".local/share/Steam/steamapps/common/Game/saves/slot",
        ".local/share/Steam/userdata/123/42/remote/save",
        ".local/share/Steam/steamui/movies/opening",
        ".local/share/Steam/config/loginusers.vdf",
        ".local/share/Steam/config/config.vdf",
        ".steam/steam.pid",
    ];
    for path in untouched {
        write(home, path, "untouched");
    }
    for (_, dir) in CACHE {
        write(home, &format!("{dir}/content"), "old");
    }
    let group = home.join(ROOT).join("steam-cache");
    let msg = apply(home, "steam-cache-reset").unwrap();
    assert!(msg.contains("Moved 4"));
    assert_eq!(group.metadata().unwrap().mode() & 0o777, 0o700);
    assert_eq!(
        group.join(RECEIPT).metadata().unwrap().mode() & 0o777,
        0o600
    );
    for (key, dir) in CACHE {
        assert!(!home.join(dir).exists());
        assert_eq!(read(group.join(key).join("content")), "old");
    }
    for path in untouched {
        assert_eq!(read(home.join(path)), "untouched");
    }
    write(home, ".local/share/Steam/config/htmlcache/content", "new");
    assert!(apply(home, "steam-cache-reset").is_err());
    let msg = apply(home, "steam-cache-restore").unwrap();
    assert!(msg.contains("Restored 4"));
    assert!(!group.exists());
    assert_eq!(
        read(retired(home, "steam-cache").join("html/content")),
        "new"
    );
    for (_, dir) in CACHE {
        assert_eq!(read(home.join(dir).join("content")), "old");
    }
    assert!(apply(home, "steam-cache-restore").is_err());
}

#[test]
fn native_client_settings_leave_accounts_and_caches_alone() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let accounts = write(
        home,
        ".local/share/Steam/config/loginusers.vdf",
        "signed-in",
    );
    let cache = write(home, ".local/share/Steam/config/htmlcache/a", "cache");
    for (key, file) in CONFIG {
        write(home, file, key);
    }
    apply(home, "steam-config-reset").unwrap();
    assert_eq!(read(accounts), "signed-in");
    assert_eq!(read(cache), "cache");
    for (key, file) in CONFIG {
        assert!(!home.join(file).exists());
        assert_eq!(read(home.join(ROOT).join("steam-config").join(key)), *key);
    }
    let new = write(home, CONFIG[0].1, "new config");
    apply(home, "steam-config-restore").unwrap();
    assert_eq!(read(new), CONFIG[0].0);
    for (key, file) in CONFIG {
        assert_eq!(read(home.join(file)), *key);
    }
    assert_eq!(
        read(retired(home, "steam-config").join("config.vdf")),
        "new config"
    );
}

#[test]
fn native_and_flatpak_state_never_mix() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let native = write(home, ".local/share/Steam/.cef-cache/a", "native");
    let flat = home.join(".var/app/com.valvesoftware.Steam");
    let file = write(&flat, "data/Steam/config/config.vdf", "cfg");
    let html = write(&flat, "cache/Steam/htmlcache/a", "html");
    let cef = write(&flat, "data/Steam/.cef-cache/a", "cef");
    apply(home, "steam-cache-reset-flatpak").unwrap();
    assert!(!html.exists() && !cef.exists());
    assert_eq!(read(&file), "cfg");
    apply(home, "steam-config-reset-flatpak").unwrap();
    assert!(!file.exists());
    assert_eq!(read(&native), "native");
    apply(home, "steam-cache-restore-flatpak").unwrap();
    apply(home, "steam-config-restore-flatpak").unwrap();
    assert_eq!(read(native), "native");
    assert_eq!(read(html), "html");
    assert_eq!(read(cef), "cef");
    assert_eq!(read(file), "cfg");
}

#[test]
fn gamescope_only_moves_the_three_fixed_user_directories() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let other = write(home, ".config/gamescope-old/setting", "other");
    let steam = write(home, ".local/share/Steam/.cef-cache/test", "steam");
    let pid = write(home, ".steam/steam.pid", "12345");
    for (key, dir) in GAMESCOPE {
        write(home, &format!("{dir}/setting"), key);
    }
    apply(home, "gamescope-reset").unwrap();
    for (key, dir) in GAMESCOPE {
        assert!(!home.join(dir).exists());
        assert_eq!(
            read(home.join(ROOT).join("gamescope").join(key).join("setting")),
            *key
        );
    }
    assert_eq!(read(other), "other");
    assert_eq!(read(steam), "steam");
    assert_eq!(read(pid), "12345");
    apply(home, "gamescope-restore").unwrap();
    for (key, dir) in GAMESCOPE {
        assert_eq!(read(home.join(dir).join("setting")), *key);
    }
}

#[test]
fn invalid_scope_target_and_architecture_are_rejected() {
    for op in [
        "steam-cache-reset",
        "steam-cache-restore",
        "steam-config-reset",
        "steam-config-restore",
        "steam-cache-reset-flatpak",
        "steam-cache-restore-flatpak",
        "steam-config-reset-flatpak",
        "steam-config-restore-flatpak",
        "gamescope-reset",
        "gamescope-restore",
    ] {
        assert!(Action::parse(op, Scope::System, "").is_err());
        assert!(Action::parse(op, Scope::User, "/arbitrary/path").is_err());
        let action = Action::parse(op, Scope::User, "").unwrap();
        assert!(action.allowed_on(BuildArchitecture::X86_64));
        assert!(!action.allowed_on(BuildArchitecture::Aarch64));
        assert!(!action.can_cancel());
        for en in [true, false] {
            let view = action.plan(en);
            assert!(view.contains(ROOT));
            assert_eq!(view.contains(FLATPAK), op.ends_with("-flatpak"));
        }
    }
    for op in [
        "gamescope-reset-flatpak",
        "steam-cache-restore-flatpak-flatpak",
        "steam-config-purge",
        "gamescope-clear",
    ] {
        assert!(Action::parse(op, Scope::User, "").is_err());
    }
}

#[test]
fn missing_state_busy_session_and_concurrent_run_cannot_report_success() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    assert!(apply(home, "gamescope-reset").is_err());
    assert!(apply(home, "gamescope-restore").is_err());
    let f = write(home, ".config/gamescope/config", "old");
    let request = Request::parse("gamescope-reset").unwrap();
    assert!(
        request
            .apply(home, uid(), || Err(refuse("active game")))
            .is_err()
    );
    assert!(
        request
            .apply(home, uid().wrapping_add(1), || Ok(()))
            .is_err()
    );
    let lock = File::open(home).unwrap();
    lock.try_lock().unwrap();
    assert!(apply(home, "gamescope-reset").is_err());
    assert_eq!(read(f), "old");
    assert!(!home.join(ROOT).exists());
}

#[test]
fn symlinks_shared_parents_hardlinks_and_wrong_types_block_the_entire_group() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let a = write(home, CONFIG[0].1, "original");
    let victim = write(home, "unrelated", "other");
    let b = home.join(CONFIG[1].1);
    symlink(&victim, &b).unwrap();
    assert!(apply(home, "steam-config-reset").is_err());
    fs::remove_file(&b).unwrap();
    fs::hard_link(&victim, &b).unwrap();
    assert!(apply(home, "steam-config-reset").is_err());
    fs::remove_file(&b).unwrap();
    fs::create_dir(&b).unwrap();
    assert!(apply(home, "steam-config-reset").is_err());
    assert_eq!(read(a), "original");
    assert_eq!(read(victim), "other");
    let outside = tempdir().unwrap();
    let setting = write(outside.path(), "gamescope/config", "unchanged");
    symlink(outside.path(), home.join(".config")).unwrap();
    assert!(apply(home, "gamescope-reset").is_err());
    assert_eq!(read(setting), "unchanged");
    let cache = write(home, ".cache/Steam/htmlcache/a", "cache");
    fs::set_permissions(home.join(".cache"), fs::Permissions::from_mode(0o777)).unwrap();
    assert!(apply(home, "steam-cache-reset").is_err());
    assert_eq!(read(cache), "cache");
    assert!(!home.join(ROOT).exists());
}

#[test]
fn linked_or_nonprivate_backup_root_is_never_used() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let source = write(home, CONFIG[0].1, "cfg");
    let outside = tempdir().unwrap();
    let root = home.join(ROOT);
    symlink(outside.path(), &root).unwrap();
    assert!(apply(home, "steam-config-reset").is_err());
    assert!(outside.path().read_dir().unwrap().next().is_none());
    fs::remove_file(&root).unwrap();
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(apply(home, "steam-config-reset").is_err());
    assert_eq!(read(source), "cfg");
}

#[test]
fn changed_receipt_backup_or_live_symlink_prevents_restore() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let file = write(home, CONFIG[0].1, "cfg");
    apply(home, "steam-config-reset").unwrap();
    let store = home.join(ROOT).join("steam-config");
    let receipt = store.join(RECEIPT);
    let original = read(&receipt);
    for malformed in [
        original.replace("\"slot\":0", "\"slot\":500"),
        original.replace("steam-config", "flatpak-config"),
        " ".repeat(8192),
    ] {
        assert_ne!(malformed, original);
        fs::write(&receipt, malformed).unwrap();
        assert!(apply(home, "steam-config-restore").is_err());
        assert!(!file.exists());
    }
    fs::write(&receipt, original).unwrap();
    let unrelated = write(home, "other", "other");
    symlink(&unrelated, &file).unwrap();
    assert!(apply(home, "steam-config-restore").is_err());
    assert_eq!(read(unrelated), "other");
    fs::remove_file(&file).unwrap();
    fs::write(&file, "replacement").unwrap();
    fs::write(store.join("config.vdf"), "modified backup").unwrap();
    assert!(apply(home, "steam-config-restore").is_err());
    assert_eq!(read(file), "replacement");
}

#[test]
fn a_failed_second_rename_rolls_back_the_first() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let first = write(home, CONFIG[0].1, "a");
    let second = write(home, CONFIG[1].1, "b");
    let victim = write(home, "unrelated", "other");
    let old = home.join("moved-by-other-process");
    let result = Request::parse("steam-config-reset")
        .unwrap()
        .apply(home, uid(), || {
            if !first.exists() && !old.exists() {
                fs::rename(&second, &old)?;
                symlink(&victim, &second)?;
            }
            Ok(())
        });
    assert!(result.unwrap_err().to_string().contains("reversed"));
    assert!(!home.join(ROOT).join("steam-config").exists());
    assert_eq!(read(first), "a");
    assert_eq!(read(old), "b");
    assert_eq!(read(victim), "other");
    assert!(second.is_symlink());
}

#[test]
fn interrupted_reset_and_restore_can_both_be_resumed() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let a = write(home, CONFIG[0].1, "a");
    let b = write(home, CONFIG[1].1, "b");
    let idle = || {
        if a.exists() {
            Ok(())
        } else {
            Err(refuse("client started"))
        }
    };
    let request = Request::parse("steam-config-reset").unwrap();
    assert!(request.apply(home, uid(), idle).is_err());
    assert!(!a.exists());
    assert_eq!(read(&b), "b");
    apply(home, "steam-config-restore").unwrap();
    assert_eq!(read(&a), "a");
    assert_eq!(read(&b), "b");

    apply(home, "steam-config-reset").unwrap();
    fs::write(&a, "new a").unwrap();
    fs::write(&b, "new b").unwrap();
    let request = Request::parse("steam-config-restore").unwrap();
    let idle = || {
        if read(&a) == "a" {
            Err(refuse("client started"))
        } else {
            Ok(())
        }
    };
    assert!(request.apply(home, uid(), idle).is_err());
    assert_eq!(read(&a), "a");
    assert_eq!(read(&b), "new b");
    let store = home.join(ROOT).join("steam-config");
    assert_eq!(read(store.join("config.vdf")), "new a");
    assert_eq!(read(store.join("registry.vdf")), "b");
    apply(home, "steam-config-restore").unwrap();
    assert_eq!(read(a), "a");
    assert_eq!(read(b), "b");
    assert!(!store.exists());
}

#[test]
fn session_checks_detect_multiple_helpers_and_renamed_processes_without_blocking_kwin() {
    let proc = tempdir().unwrap();
    write(proc.path(), "1/comm", "kwin_wayland\n");
    symlink("/usr/bin/kwin_wayland", proc.path().join("1/exe")).unwrap();
    write(proc.path(), "2/comm", "steamos-toolbox\n");
    symlink("/usr/bin/steamos-toolbox", proc.path().join("2/exe")).unwrap();
    fs::create_dir(proc.path().join("3")).unwrap(); // process exited before inspection
    check_session_processes(proc.path(), uid()).unwrap();

    for name in [
        "Steam",
        "steam.sh",
        "SteamWebHelper.",
        "steam-runtime-l",
        "gamescope-sessi",
    ] {
        write(proc.path(), "4/comm", &format!("{name}\n"));
        assert!(
            check_session_processes(proc.path(), uid()).is_err(),
            "{name}"
        );
    }
    write(proc.path(), "4/comm", "worker\n");
    symlink("/mock/Steam (deleted)", proc.path().join("4/exe")).unwrap();
    write(proc.path(), "5/comm", "game-thread\n");
    symlink("/mock/gamescope", proc.path().join("5/exe")).unwrap();
    assert!(check_session_processes(proc.path(), uid()).is_err());
    fs::remove_file(proc.path().join("4/exe")).unwrap();
    assert!(check_session_processes(proc.path(), uid()).is_err());
    fs::remove_file(proc.path().join("5/exe")).unwrap();
    check_session_processes(proc.path(), uid()).unwrap();
    write(proc.path(), "5/exe", "not a link");
    assert!(check_session_processes(proc.path(), uid()).is_err());
}

#[test]
fn session_started_after_the_last_move_keeps_a_recoverable_receipt() {
    let home = tempdir().unwrap();
    let file = write(home.path(), CONFIG[0].1, "cfg");
    let applied = Request::parse("steam-config-reset")
        .unwrap()
        .apply(home.path(), uid(), || {
            if file.exists() {
                Ok(())
            } else {
                Err(refuse("session started"))
            }
        });
    assert!(
        applied
            .unwrap_err()
            .to_string()
            .contains("did not complete")
    );
    assert!(!file.exists());
    apply(home.path(), "steam-config-restore").unwrap();
    assert_eq!(read(file), "cfg");
}
