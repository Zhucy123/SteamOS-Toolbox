//! Reversible, per-directory replacements for legacy reset scripts.
//! Never read account files, stop programs or erase a shared temporary directory.
use crate::safe_fs;
use std::{env, fs, io, os::unix::fs::MetadataExt, path::Path};

fn location(key: &str) -> io::Result<&'static str> {
    match key {
        "steam" => Ok(".local/share/Steam/config"),
        "steam-web" => Ok(".local/share/Steam/config/htmlcache"),
        "gamescope" => Ok(".config/gamescope"),
        "session" => Ok(".config/gamescope-session"),
        "gamescope-state" => Ok(".local/share/gamescope"),
        _ => Err(io::Error::other("Choose an existing configuration group.")),
    }
}

pub fn plan(key: &str, restore: bool, en: bool) -> io::Result<String> {
    let relative = location(key)?;
    let current = format!("~/{relative}");
    let backup = format!("{current}.classic-backup");
    let (from, to) = if restore {
        (backup, current)
    } else {
        (current, backup)
    };
    let explain = if en {
        "Quit games, Steam and Gamescope first. Move this directory without reading files or overwriting an existing destination. You may need to sign in again. If the app recreated the destination, set it aside manually before restoring."
    } else {
        "请先退出游戏、Steam 和 Gamescope。仅移动这个目录，不读取文件内容、不覆盖已有目标。可能要重新登录。若应用重新生成了目录，恢复前请自行移开新目录。"
    };
    Ok(format!("{explain}\n{from}\n→ {to}"))
}

pub fn apply(key: &str, restore: bool) -> io::Result<String> {
    safe_fs::require_steam_closed()?;
    let uid = unsafe { libc::geteuid() };
    if uid == 0 {
        return Err(io::Error::other("Use your desktop account."));
    }
    let home = env::var_os("HOME").ok_or_else(|| io::Error::other("Missing home."))?;
    move_private(Path::new(&home), uid, key, restore)
}

fn move_private(home: &Path, uid: u32, key: &str, restore: bool) -> io::Result<String> {
    let dir = home.join(location(key)?);
    let parked = dir.with_file_name(format!(
        "{}.classic-backup",
        dir.file_name().unwrap().to_string_lossy()
    ));
    let (from, to) = if restore {
        (parked, dir)
    } else {
        (dir, parked)
    };
    if !home.is_absolute() || home.canonicalize()? != home {
        return Err(io::Error::other("Expected a canonical home directory."));
    }
    for path in from.ancestors().take_while(|p| p.starts_with(home)) {
        let m = fs::symlink_metadata(path)?;
        if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "Expected a private, owned directory without links.",
            ));
        }
    }
    safe_fs::rename_new(&from, &to)?;
    Ok(to.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture_is_reversible_and_cannot_overwrite() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let uid = fs::metadata(home).unwrap().uid();
        let path = home.join(".config/gamescope");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("sample"), "old").unwrap();
        move_private(home, uid, "gamescope", false).unwrap();
        assert!(!path.exists());
        fs::create_dir(&path).unwrap();
        assert!(move_private(home, uid, "gamescope", true).is_err());
        fs::rename(&path, home.join("new")).unwrap();
        move_private(home, uid, "gamescope", true).unwrap();
        assert_eq!(fs::read_to_string(path.join("sample")).unwrap(), "old");
        assert!(move_private(home, uid, "../other", false).is_err());
    }

    #[test]
    fn links_are_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        fs::create_dir(home.join("gamescope")).unwrap();
        std::os::unix::fs::symlink(home, home.join(".config")).unwrap();
        assert!(move_private(home, fs::metadata(home).unwrap().uid(), "gamescope", false).is_err());
        assert!(home.join("gamescope").is_dir());
    }
}
