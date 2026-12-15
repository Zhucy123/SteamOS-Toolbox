use std::{ffi::CString, fs, io, os::unix::ffi::OsStrExt, path::Path};

/// Image reviews show this exact path. Reject ambiguous display controls and
/// special paths before review; the worker must still validate the opened file.
pub(crate) fn reviewable_image_path(value: &str) -> bool {
    let path = Path::new(value);
    value.len() < 4096
        && value.trim() == value
        && path.is_absolute()
        && path.file_name().is_some()
        && !value.ends_with('/')
        && !value.ends_with("/.")
        && !["/dev", "/sys", "/proc"].iter().any(|p| path.starts_with(p))
        && !path.components().any(|c| c == std::path::Component::ParentDir)
        && !value.chars().any(|c| {
            c.is_control()
                || matches!(c, '|' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
}

pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    rename_with(from, to, libc::RENAME_NOREPLACE)
}

pub(crate) fn rename_exchange(from: &Path, to: &Path) -> io::Result<()> {
    rename_with(from, to, libc::RENAME_EXCHANGE)
}

fn rename_with(from: &Path, to: &Path, flags: libc::c_uint) -> io::Result<()> {
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            flags,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(crate) fn require_steam_closed() -> io::Result<()> {
    reject_running_steam(Path::new("/proc"), |path| fs::read_to_string(path))
}

fn reject_running_steam(
    proc: &Path,
    read_comm: impl Fn(&Path) -> io::Result<String>,
) -> io::Result<()> {
    for entry in fs::read_dir(proc)? {
        let entry = entry?;
        if !entry
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        let name = match read_comm(&entry.path().join("comm")) {
            Ok(name) => name,
            // A process may exit after readdir: procfs returns ENOENT if the
            // name disappeared, or ESRCH if the inode remains but its PID is gone.
            Err(e)
                if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        };
        let name = name.trim();
        if matches!(
            name,
            "steam" | "steamwebhelper" | "wineserver" | "pressure-vessel" | "reaper"
        ) || name.starts_with("steam-")
            || name.starts_with("wineserver")
        {
            return Err(io::Error::other(
                "Close Steam and running games before making this change.",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exited_processes_are_ignored() {
        let proc = tempfile::tempdir().unwrap();
        fs::create_dir(proc.path().join("123")).unwrap();
        for errno in [libc::ENOENT, libc::ESRCH] {
            assert!(
                reject_running_steam(proc.path(), |_| Err(io::Error::from_raw_os_error(errno)))
                    .is_ok()
            );
        }
        assert_eq!(
            reject_running_steam(proc.path(), |_| Err(io::Error::from_raw_os_error(
                libc::EACCES
            )))
            .unwrap_err()
            .raw_os_error(),
            Some(libc::EACCES)
        );
        for name in ["steam", "steamwebhelper", "pressure-vessel", "wineserver64"] {
            assert!(reject_running_steam(proc.path(), |_| Ok(name.to_owned())).is_err());
        }
        assert!(reject_running_steam(proc.path(), |_| Ok("cargo".to_owned())).is_ok());
    }
}
