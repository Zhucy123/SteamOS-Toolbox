//! Create user-owned launchers from a verified Flatpak ID, never from external Exec text.
use crate::flatpak::{self, Scope};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Component, Path, PathBuf},
};

fn owned_directory(path: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "Expected a real directory writable only by the desktop user.",
        ));
    }
    Ok(())
}

fn parse_desktop(config: &str, home: &Path) -> io::Result<PathBuf> {
    let mut choices = config
        .lines()
        .map(str::trim)
        .filter_map(|line| line.strip_prefix("XDG_DESKTOP_DIR="));
    let Some(value) = choices.next() else {
        return Ok(home.join("Desktop"));
    };
    if choices.next().is_some() {
        return Err(io::Error::other("Duplicate XDG Desktop directories."));
    }
    let value = value
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .filter(|s| {
            !s.chars()
                .any(|c| c.is_control() || matches!(c, '\\' | '"' | '`'))
        })
        .ok_or_else(|| io::Error::other("Unsupported XDG Desktop directory syntax."))?;
    let path = if let Some(rel) = value.strip_prefix("$HOME/") {
        if rel.contains('$') || Path::new(rel).is_absolute() {
            return Err(io::Error::other(
                "Only a literal path below HOME is supported.",
            ));
        }
        home.join(rel)
    } else if !value.contains('$') && Path::new(value).is_absolute() {
        PathBuf::from(value)
    } else {
        return Err(io::Error::other("XDG Desktop is disabled or outside HOME."));
    };
    let relative = path.strip_prefix(home).map_err(io::Error::other)?;
    if relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(io::Error::other(
            "The Desktop must be a directory below HOME.",
        ));
    }
    Ok(path)
}

fn desktop_directory(home: &Path, config_home: &Path) -> io::Result<PathBuf> {
    let path = config_home.join("user-dirs.dirs");
    let settings = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => {
            let meta = file.metadata()?;
            if !meta.is_file()
                || meta.uid() != unsafe { libc::geteuid() }
                || meta.mode() & 0o022 != 0
            {
                return Err(io::Error::other(
                    "XDG settings are not a private user file.",
                ));
            }
            let mut text = String::new();
            file.take(8193).read_to_string(&mut text)?;
            if text.len() > 8192 {
                return Err(io::Error::other("XDG settings are too large."));
            }
            text
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    parse_desktop(&settings, home)
}

fn write_shortcut(
    home: &Path,
    desktop: &Path,
    scope: Scope,
    name: &str,
    id: &str,
) -> io::Result<PathBuf> {
    if !flatpak::valid_app(id) {
        return Err(io::Error::other("Invalid Flatpak ID."));
    }
    let relative = desktop.strip_prefix(home).map_err(io::Error::other)?;
    let mut current = home.to_path_buf();
    owned_directory(&current)?;
    for part in relative.components() {
        let Component::Normal(dir) = part else {
            return Err(io::Error::other("Invalid Desktop directory."));
        };
        current.push(dir);
        owned_directory(&current)?;
    }
    if current == home || current.canonicalize()? != current {
        return Err(io::Error::other(
            "The Desktop must be a real directory below HOME.",
        ));
    }
    let suffix = if matches!(scope, Scope::User) {
        "user"
    } else {
        "system"
    };
    let destination = current.join(format!("{id}.toolbox-{suffix}.desktop"));
    let sanitized = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect::<String>()
        .replace('\\', "\\\\");
    let label = if sanitized.is_empty() { id } else { &sanitized };
    let mut temporary = tempfile::NamedTempFile::new_in(&current)?;
    writeln!(
        temporary,
        "[Desktop Entry]\nType=Application\nName={label}\nExec=/usr/bin/flatpak run {} {id}\nIcon={id}\nTerminal=false",
        scope.flag()
    )?;
    temporary
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o700))?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(&destination)
        .map_err(|e| e.error)?;
    Ok(destination)
}

pub fn create(scope: Scope, id: &str) -> io::Result<PathBuf> {
    if unsafe { libc::geteuid() } == 0 {
        return Err(io::Error::other(
            "Run this action as the desktop user, not root.",
        ));
    }
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("Absolute HOME is required."))?
        .canonicalize()?;
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let desktop = desktop_directory(&home, &config)?;
    let flatpak::Status::Available(apps) = flatpak::installed_for(Some(scope)) else {
        return Err(io::Error::other(
            "Could not read installed apps for the selected scope.",
        ));
    };
    let app = apps.iter().find(|a| a.id == id).ok_or_else(|| {
        io::Error::other("This exact Flatpak ID is not installed in the selected scope.")
    })?;
    write_shortcut(&home, &desktop, scope, &app.name, &app.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xdg_desktop_is_literal_and_confined_to_home() {
        let home = Path::new("/home/user");
        assert_eq!(
            parse_desktop("XDG_DESKTOP_DIR=\"$HOME/中文 桌面\"", home).unwrap(),
            home.join("中文 桌面")
        );
        for value in [
            "$HOME/",
            "$HOME/../other",
            "/tmp",
            "`id`",
            "$HOME/$(id)",
            "$HOME//etc",
        ] {
            assert!(parse_desktop(&format!("XDG_DESKTOP_DIR=\"{value}\""), home).is_err());
        }
    }

    #[test]
    fn entry_has_exact_exec_and_never_overwrites_or_follows_desktop_link() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let desktop = home.join("Desktop");
        fs::create_dir(&desktop).unwrap();
        let path = write_shortcut(
            &home,
            &desktop,
            Scope::User,
            "App\nExec=bad",
            "org.example.App",
        )
        .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.lines()
                .filter(|row| row.starts_with("Exec="))
                .collect::<Vec<_>>(),
            ["Exec=/usr/bin/flatpak run --user org.example.App"]
        );
        assert!(
            write_shortcut(
                &home,
                &desktop,
                Scope::User,
                "Replacement",
                "org.example.App"
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(path).unwrap(), text);
        let link = home.join("LinkedDesktop");
        std::os::unix::fs::symlink(&desktop, &link).unwrap();
        assert!(write_shortcut(&home, &link, Scope::System, "App", "org.example.App").is_err());
    }
}
