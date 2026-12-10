use std::{ffi::CString, fs, io, os::unix::ffi::OsStrExt, path::Path};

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
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        if !entry
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        let name = match fs::read_to_string(entry.path().join("comm")) {
            Ok(name) => name,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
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
