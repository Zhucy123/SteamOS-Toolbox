//! User-owned launchers for installed Flatpaks and the running Toolbox binary.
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

fn pin_directory(home: &Path, desktop: &Path, create: bool) -> io::Result<fs::File> {
    let relative = desktop.strip_prefix(home).map_err(io::Error::other)?;
    let mut current = home.to_path_buf();
    owned_directory(&current)?;
    for part in relative.components() {
        let Component::Normal(dir) = part else {
            return Err(io::Error::other("Invalid Desktop directory."));
        };
        current.push(dir);
        if create
            && let Err(e) = fs::create_dir(&current)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
        owned_directory(&current)?;
    }
    if current == home || current.canonicalize()? != current {
        return Err(io::Error::other(
            "The Desktop must be a real directory below HOME.",
        ));
    }
    let dir = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&current)?;
    let m = dir.metadata()?;
    if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0 {
        return Err(io::Error::other("Desktop ownership changed."));
    }
    Ok(dir)
}

fn write_entry(home: &Path, desktop: &Path, filename: &str, entry: &str) -> io::Result<PathBuf> {
    let dir = pin_directory(home, desktop, false)?;
    write_pinned(&dir, filename, entry, 0o700)?;
    Ok(desktop.join(filename))
}

fn write_pinned(dir: &fs::File, filename: &str, entry: &str, mode: u32) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let pinned = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    let mut temporary = tempfile::NamedTempFile::new_in(&pinned)?;
    temporary.write_all(entry.as_bytes())?;
    temporary
        .as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(pinned.join(filename))
        .map_err(|e| e.error)?;
    Ok(())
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
    let suffix = if matches!(scope, Scope::User) {
        "user"
    } else {
        "system"
    };
    let sanitized = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect::<String>()
        .replace('\\', "\\\\");
    let label = if sanitized.is_empty() { id } else { &sanitized };
    write_entry(
        home,
        desktop,
        &format!("{id}.toolbox-{suffix}.desktop"),
        &format!(
            "[Desktop Entry]\nType=Application\nName={label}\nExec=/usr/bin/flatpak run {} {id}\nIcon={id}\nTerminal=false\n",
            scope.flag()
        ),
    )
}

fn user_home() -> io::Result<PathBuf> {
    if unsafe { libc::geteuid() } == 0 {
        return Err(io::Error::other(
            "Run this action as the desktop user, not root.",
        ));
    }
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("Absolute HOME is required."))?
        .canonicalize()
}

fn user_desktop() -> io::Result<(PathBuf, PathBuf)> {
    let home = user_home()?;
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let desktop = desktop_directory(&home, &config)?;
    Ok((home, desktop))
}

pub(crate) fn safe_exec_path(program: &Path) -> io::Result<&str> {
    program
        .to_str()
        .filter(|p| {
            program.is_absolute()
                && p.len() <= 4096
                && p.chars()
                    .all(|c| c.is_alphanumeric() || "/._-+ ".contains(c))
        })
        .ok_or_else(|| {
            io::Error::other("Use a fixed path without shell or desktop field-code characters.")
        })
}

const TOOLBOX_ID: &str = "org.steamos_toolbox.Toolbox";
const CLOVER_ID: &str = "org.steamos_toolbox.CloverSettings";

pub fn app_id(clover: bool) -> &'static str {
    if clover { CLOVER_ID } else { TOOLBOX_ID }
}

fn data_home(home: &Path) -> PathBuf {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"))
}

// Keep registration repeatable without replacing the user's own launchers.
fn register_file(home: &Path, folder: &Path, name: &str, contents: &str) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let dir = pin_directory(home, folder, true)?;
    match write_pinned(&dir, name, contents, 0o644) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(format!("/proc/self/fd/{}/{name}", dir.as_raw_fd()))?;
            let mut current = Vec::new();
            if file.metadata()?.is_file() {
                file.take(contents.len() as u64 + 1)
                    .read_to_end(&mut current)?;
                if current == contents.as_bytes() {
                    return Ok(());
                }
            }
            Err(io::Error::new(
                e.kind(),
                format!("Keeping existing {}", folder.join(name).display()),
            ))
        }
        result => result,
    }
}

fn install_icon(home: &Path, data: &Path) -> io::Result<()> {
    register_file(
        home,
        &data.join("icons/hicolor/scalable/apps"),
        &format!("{TOOLBOX_ID}.svg"),
        include_str!("../ui/icons/toolbox.svg"),
    )
}

pub fn register_desktop_icons() -> io::Result<()> {
    let home = user_home()?;
    let program = env::current_exe()?;
    canonical_program(&program)?;
    register_at(&home, &data_home(&home), &program)
}

fn register_at(home: &Path, data: &Path, program: &Path) -> io::Result<()> {
    let entries = [
        (TOOLBOX_ID, toolbox_entry(program)?),
        (CLOVER_ID, clover_entry(program)?),
    ];
    install_icon(home, data)?;
    for (id, entry) in entries {
        register_file(
            home,
            &data.join("applications"),
            &format!("{id}.desktop"),
            &format!("{entry}NoDisplay=true\n"),
        )?;
    }
    Ok(())
}

fn clover_entry(program: &Path) -> io::Result<String> {
    let text = safe_exec_path(program)?;
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=Clover Settings\nName[zh_CN]=Clover 引导设置\nExec=\"{text}\" --clover-settings\nIcon={TOOLBOX_ID}\nStartupWMClass={CLOVER_ID}\nTerminal=false\n"
    ))
}

fn toolbox_entry(program: &Path) -> io::Result<String> {
    let text = safe_exec_path(program)?;
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=SteamOS Toolbox\nName[zh_CN]=SteamOS 工具箱\nExec=\"{text}\"\nIcon={TOOLBOX_ID}\nStartupWMClass={TOOLBOX_ID}\nTerminal=false\n"
    ))
}

pub fn create_toolbox_shortcut(clover: bool) -> io::Result<PathBuf> {
    let (home, desktop) = user_desktop()?;
    let program = env::current_exe()?;
    let (name, entry) = if clover {
        (
            "org.steamos_toolbox.CloverSettings.desktop",
            clover_entry(&program)?,
        )
    } else {
        (
            "org.steamos_toolbox.Toolbox.desktop",
            toolbox_entry(&program)?,
        )
    };
    if canonical_program(&program).is_err() {
        return Err(io::Error::other(
            "The running Toolbox executable could not be verified at a stable path.",
        ));
    }
    install_icon(&home, &data_home(&home))?;
    write_entry(&home, &desktop, name, &entry)
}

// Opening this shortcut goes through the same payload checks and private
// profile as the in-app launch. Do not point at a vendor script or DLL.
pub(crate) fn watt_desktop(remove: bool) -> io::Result<PathBuf> {
    use std::os::fd::AsRawFd;
    const NAME: &str = "org.steamos_toolbox.WattToolkit.desktop";
    let (home, desktop) = user_desktop()?;
    let program = env::current_exe()?;
    canonical_program(&program)?;
    let program = safe_exec_path(&program)?;
    let icon = home.join(".local/share/steamos-toolbox/watt/active/Icons/Watt-Toolkit.png");
    let icon = safe_exec_path(&icon)?;
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Watt Toolkit (Steam++)\nExec=\"{program}\" --action watt-launch --apply\nIcon={icon}\nTerminal=false\nCategories=Network;Game;\n"
    );
    let dir = pin_directory(&home, &desktop, false)?;
    if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "Another Desktop operation is in progress.",
        ));
    }
    if !remove {
        write_pinned(&dir, NAME, &entry, 0o700)?;
        dir.sync_all()?;
        return Ok(desktop.join(NAME));
    }
    let checked = |path: &Path| -> io::Result<(u64, u64)> {
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let m = file.metadata()?;
        let mut contents = Vec::new();
        if !m.is_file()
            || m.uid() != unsafe { libc::geteuid() }
            || m.nlink() != 1
            || m.mode() & 0o7777 != 0o700
            || m.len() != entry.len() as u64
        {
            return Err(io::Error::other("Not an owned Watt Toolkit shortcut."));
        }
        file.take(m.len() + 1).read_to_end(&mut contents)?;
        if contents != entry.as_bytes() {
            return Err(io::Error::other(
                "Watt Toolkit shortcut changed; keeping it.",
            ));
        }
        Ok((m.dev(), m.ino()))
    };
    let pinned = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    let destination = pinned.join(NAME);
    let identity = checked(&destination)?;
    let archive = tempfile::Builder::new()
        .prefix(".watt-shortcut-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(&pinned)?
        .keep();
    let file = archive.join("shortcut");
    if let Err(err) = crate::safe_fs::rename_new(&destination, &file) {
        let _ = fs::remove_dir(&archive);
        return Err(err);
    }
    let deleted = checked(&file).and_then(|current| {
        if current != identity {
            return Err(io::Error::other(
                "Watt Toolkit shortcut changed during removal.",
            ));
        }
        fs::remove_file(&file)
    });
    if let Err(err) = deleted {
        if let Err(problem) = crate::safe_fs::rename_new(&file, &destination) {
            return Err(io::Error::other(format!(
                "{err} Restore failed: {problem}. Check {:?} on your Desktop.",
                archive.file_name().unwrap()
            )));
        }
        fs::remove_dir(archive)?;
        return Err(err);
    }
    fs::remove_dir(archive)?;
    dir.sync_all()?;
    Ok(desktop.join(NAME))
}

pub fn managed_shortcut(store: &Path, key: &str, apply: bool) -> io::Result<PathBuf> {
    const NAME: &str = "org.steamos_toolbox.ManagedToolbox.desktop";
    let (home, desktop) = user_desktop()?;
    let program = env::current_exe()?;
    canonical_program(&program)?;
    if program.starts_with(store) {
        return Err(io::Error::other(
            "Create this shortcut from a separate, stable Toolbox bootstrap outside the release store.",
        ));
    }
    let program = safe_exec_path(&program)?;
    let path = safe_exec_path(store)?;
    crate::release_verify::managed::status(store, key)?;
    if !apply {
        return Ok(desktop.join(NAME));
    }
    let entry = format!(
        concat!(
            "[Desktop Entry]\nType=Application\n",
            "Name=SteamOS Toolbox (managed)\nName[zh_CN]=SteamOS 工具箱（托管版）\n",
            "Exec=\"{program}\" --managed-release launch --public-key {key} --to \"{path}\"\n",
            "Icon={icon}\nStartupWMClass={icon}\nTerminal=false\n"
        ),
        icon = TOOLBOX_ID,
        program = program,
        key = key,
        path = path,
    );
    install_icon(&home, &data_home(&home))?;
    write_entry(&home, &desktop, NAME, &entry)
}

fn canonical_program(program: &Path) -> io::Result<()> {
    let expected = fs::metadata("/proc/self/exe")?;
    let actual = fs::symlink_metadata(program)?;
    let uid = unsafe { libc::geteuid() };
    if !actual.is_file()
        || (actual.uid() != uid && actual.uid() != 0)
        || actual.mode() & 0o022 != 0
        || actual.mode() & 0o111 == 0
        || (actual.dev(), actual.ino()) != (expected.dev(), expected.ino())
        || program.canonicalize()? != program
    {
        return Err(io::Error::other(
            "Running executable does not match its on-disk path.",
        ));
    }
    Ok(())
}

const LEGACY_NAME: &str = "Deck工具箱.desktop";
const SAVED_NAME: &str = ".steamos-toolbox-legacy-Deck工具箱.desktop.bak";

fn legacy_snapshot(path: &Path, home: &Path) -> io::Result<(u64, u64, String)> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.uid() != unsafe { libc::geteuid() }
        || m.nlink() != 1
        || m.mode() & 0o7022 != 0
        || !(1..=4096).contains(&m.len())
    {
        return Err(io::Error::other(
            "Expected a safe single-link legacy shortcut.",
        ));
    }
    let mut text = String::new();
    (&f).take(4097).read_to_string(&mut text)?;
    let after = f.metadata()?;
    if text.len() as u64 != m.len()
        || after.len() != m.len()
        || (m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec())
            != (
                after.mtime(),
                after.mtime_nsec(),
                after.ctime(),
                after.ctime_nsec(),
            )
    {
        return Err(io::Error::other("Legacy shortcut changed during read."));
    }
    let script = home.join("steamdeck_gui.py");
    let path = safe_exec_path(&script)?;
    // Exact fixed template emitted by install_gui.sh in legacy v2.2.3.
    // Never read, interpret, move, or execute its Python target.
    if !["/usr/bin/python3", "/bin/python3"].iter().any(|python| text == format!(
        "[Desktop Entry]\nType=Application\nName=Deck工具箱\nExec={python} \"{path}\"\nIcon=input-gamepad-symbolic\nTerminal=false\nStartupNotify=true\nCategories=Utility;\n"
    )) {
        return Err(io::Error::other("This shortcut is not the exact supported legacy template."));
    }
    Ok((m.dev(), m.ino(), text))
}

pub fn legacy_desktop(restore: bool, apply: bool) -> io::Result<String> {
    legacy_in(&user_home()?, restore, apply)
}

fn legacy_in(home: &Path, restore: bool, apply: bool) -> io::Result<String> {
    use std::os::fd::AsRawFd;
    let desktop = home.join("Desktop");
    let dir = pin_directory(home, &desktop, false)?;
    let pinned = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    if apply && unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "A Toolbox Desktop transaction is already running.",
        ));
    }
    let (name, target) = if restore {
        (SAVED_NAME, LEGACY_NAME)
    } else {
        (LEGACY_NAME, SAVED_NAME)
    };
    let original = pinned.join(name);
    let destination = pinned.join(target);
    let checked = legacy_snapshot(&original, home)?;
    match fs::symlink_metadata(&destination) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(_) => {
            return Err(io::Error::other(
                "The destination already exists and was not replaced.",
            ));
        }
    }
    if apply {
        if legacy_snapshot(&original, home)? != checked {
            return Err(io::Error::other(
                "Legacy shortcut changed; nothing was moved.",
            ));
        }
        crate::safe_fs::rename_new(&original, &destination)?;
        if !legacy_snapshot(&destination, home).is_ok_and(|r| r == checked)
            || dir.sync_all().is_err()
        {
            return Err(io::Error::other(
                "File moved but verification did not finish. Check your Desktop and the hidden backup.",
            ));
        }
        Ok(format!(
            "Moved to {}. No Python or system files were changed or started.",
            desktop.join(target).display()
        ))
    } else {
        Ok(format!(
            "Verified legacy shortcut: {}. Destination: {}. No changes made. Add --apply to confirm.",
            desktop.join(name).display(),
            desktop.join(target).display()
        ))
    }
}

pub fn create(scope: Scope, id: &str) -> io::Result<PathBuf> {
    let (home, desktop) = user_desktop()?;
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
    fn legacy_desktop_parks_restores_and_never_takes_over_another_entry() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let desktop = home.join("Desktop");
        fs::create_dir(&desktop).unwrap();
        let active = desktop.join(LEGACY_NAME);
        let hidden = desktop.join(SAVED_NAME);
        let damaged = "[Desktop Entry]\nType=Application\nExec=/bin/true\n";
        fs::write(&active, damaged).unwrap();
        assert!(legacy_in(&home, false, true).is_err());
        assert!(!hidden.exists());
        let data = format!(
            "[Desktop Entry]\nType=Application\nName=Deck工具箱\nExec=/usr/bin/python3 \"{}/steamdeck_gui.py\"\nIcon=input-gamepad-symbolic\nTerminal=false\nStartupNotify=true\nCategories=Utility;\n",
            home.display()
        );
        fs::write(&active, &data).unwrap();
        let hardlink = desktop.join("hardlink");
        fs::hard_link(&active, &hardlink).unwrap();
        assert!(legacy_in(&home, false, true).is_err());
        fs::remove_file(hardlink).unwrap();
        legacy_in(&home, false, false).unwrap();
        assert!(!hidden.exists());
        legacy_in(&home, false, true).unwrap();
        assert!(!active.exists());
        assert_eq!(fs::read_to_string(&hidden).unwrap(), data);
        std::os::unix::fs::symlink("not-present", &active).unwrap();
        assert!(legacy_in(&home, true, true).is_err());
        assert!(active.is_symlink());
        fs::remove_file(&active).unwrap();
        legacy_in(&home, true, true).unwrap();
        assert_eq!(fs::read_to_string(active).unwrap(), data);
        assert!(!hidden.exists());
        assert!(!home.join("steamdeck_gui.py").exists());
    }

    #[test]
    fn registration_matches_window_ids_and_preserves_custom_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let data = home.join("data");
        let program = home.join("Toolbox App");
        register_at(home, &data, &program).unwrap();
        register_at(home, &data, &program).unwrap();
        let icon = data.join(format!("icons/hicolor/scalable/apps/{TOOLBOX_ID}.svg"));
        assert_eq!(
            fs::read_to_string(icon).unwrap(),
            include_str!("../ui/icons/toolbox.svg")
        );
        for id in [app_id(false), app_id(true)] {
            let file = data.join(format!("applications/{id}.desktop"));
            let entry = fs::read_to_string(file).unwrap();
            assert!(entry.contains(&format!("Icon={TOOLBOX_ID}\nStartupWMClass={id}\n")));
            assert!(entry.contains("NoDisplay=true"));
        }
        let file = data.join(format!("applications/{TOOLBOX_ID}.desktop"));
        fs::write(&file, "custom").unwrap();
        assert!(register_at(home, &data, &program).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "custom");
        std::os::unix::fs::symlink(&data, home.join("other")).unwrap();
        assert!(register_at(home, &home.join("other"), &program).is_err());
    }

    #[test]
    fn clover_shortcut_quotes_exactly_one_argument_and_refuses_field_codes() {
        let valid = clover_entry(Path::new("/home/user/工具箱 Files/steamos-toolbox")).unwrap();
        assert!(
            valid
                .lines()
                .any(|l| l == "Exec=\"/home/user/工具箱 Files/steamos-toolbox\" --clover-settings")
        );
        for path in [
            "relative",
            "/tmp/a%f",
            "/tmp/a$b",
            "/tmp/a=b",
            "/tmp/a\\b",
            "/tmp/a\"b",
            "/tmp/a\nb",
        ] {
            assert!(clover_entry(Path::new(path)).is_err(), "{path:?}");
        }
    }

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
