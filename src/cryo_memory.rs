//! Stage only the legacy CryoByte-style VM values for a future boot.
//! No live sysctl, zram/swap commands, system restart, or foreign file edits.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        },
    },
    path::Path,
};

const NAME: &str = "90-steamos-toolbox-cryo.conf";
const CONFIG: &str = "# Managed by SteamOS Toolbox (legacy CryoByte-style VM profile)\nvm.swappiness=1\nvm.vfs_cache_pressure=50\nvm.page-cluster=0\nvm.dirty_background_ratio=3\nvm.dirty_ratio=50\n";
const KEYS: &[&str] = &[
    "vm.swappiness",
    "vm.vfs_cache_pressure",
    "vm.page-cluster",
    "vm.dirty_background_ratio",
    "vm.dirty_ratio",
];
const DIRS: &[&str] = &[
    "etc/sysctl.d",
    "run/sysctl.d",
    "usr/local/lib/sysctl.d",
    "usr/lib/sysctl.d",
    "lib/sysctl.d",
];

#[derive(Clone, Copy, Debug)]
pub enum Operation {
    Stage,
    Rollback,
}

impl Operation {
    pub fn parse(args: &[String]) -> Result<Self, &'static str> {
        match args {
            [one] if one == "stage" => Ok(Self::Stage),
            [one] if one == "rollback" => Ok(Self::Rollback),
            _ => Err("Use cryo-memory stage or cryo-memory rollback, with no custom paths."),
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Self::Stage => {
                "Save the legacy five-value CryoByte-style memory profile for a future boot. A high dirty_ratio can keep more unwritten data in memory; this is not a universal recommendation. Does not replace swap, change ZRAM or write running kernel values."
            }
            Self::Rollback => {
                "Remove only this unchanged Toolbox profile. Running kernel and swap settings stay unchanged until the next ordinary boot."
            }
        }
    }

    pub fn config(self) -> Option<&'static str> {
        matches!(self, Self::Stage).then_some(CONFIG)
    }

    pub fn apply(self) -> io::Result<()> {
        if unsafe { libc::geteuid() } != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Only an administrator can stage the memory profile.",
            ));
        }
        if matches!(self, Self::Stage) {
            for key in KEYS {
                if !Path::new("/proc/sys").join(key.replace('.', "/")).is_file() {
                    return Err(io::Error::other(
                        "A required VM setting is missing on this kernel.",
                    ));
                }
            }
        }
        self.apply_in(Path::new("/"), 0)
    }

    pub(crate) fn apply_in(self, root: &Path, uid: u32) -> io::Result<()> {
        let path = root.join("etc/sysctl.d");
        let dir = open_directory(&path, uid)?;
        if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::other(
                "Another memory profile transaction is active.",
            ));
        }
        let pinned = std::path::PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        let target = pinned.join(NAME);
        match self {
            Self::Stage => {
                collisions(root, uid)?;
                let mut stage = tempfile::NamedTempFile::new_in(&pinned)?;
                stage.write_all(CONFIG.as_bytes())?;
                stage
                    .as_file()
                    .set_permissions(fs::Permissions::from_mode(0o644))?;
                stage.as_file().sync_all()?;
                stage.persist_noclobber(&target).map_err(|e| e.error)?;
                exact(&target, uid)?;
                dir.sync_all()?;
            }
            Self::Rollback => {
                exact(&target, uid)?;
                fs::remove_file(&target)?;
                dir.sync_all()?;
            }
        }
        Ok(())
    }
}

pub(crate) fn reset_candidate(root: &Path, uid: u32) -> io::Result<bool> {
    let dir = root.join("etc/sysctl.d");
    let target = dir.join(NAME);
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        Ok(_) => {
            open_directory(&dir, uid)?;
            exact(&target, uid)?;
            Ok(true)
        }
    }
}

fn trusted(m: &fs::Metadata, uid: u32) -> bool {
    m.uid() == uid && m.mode() & 0o022 == 0
}

fn open_directory(path: &Path, uid: u32) -> io::Result<File> {
    if path.canonicalize()? != path {
        return Err(io::Error::other("The sysctl directory must not be a link."));
    }
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    if !trusted(&f.metadata()?, uid) {
        return Err(io::Error::other(
            "The sysctl directory is not administrator-owned.",
        ));
    }
    Ok(f)
}

fn read_file(path: &Path, uid: u32) -> io::Result<String> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || !trusted(&m, uid) || m.len() > 256 * 1024 {
        return Err(io::Error::other(
            "Cannot verify sysctl configuration ownership or size.",
        ));
    }
    let mut data = String::new();
    f.take(256 * 1024 + 1).read_to_string(&mut data)?;
    if data.len() > 256 * 1024 {
        return Err(io::Error::other("Oversized sysctl configuration."));
    }
    Ok(data)
}

fn exact(path: &Path, uid: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if m.nlink() != 1 || m.mode() & 0o7777 != 0o644 || read_file(path, uid)? != CONFIG {
        return Err(io::Error::other(
            "The existing memory profile was changed; nothing was removed.",
        ));
    }
    Ok(())
}

fn conflicts(text: &str, can_override: bool) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            return false;
        }
        let key = line
            .split_once('=')
            .map_or(line, |(key, _)| key)
            .trim()
            .trim_start_matches('-')
            .replace('/', ".");
        matches!(key.as_str(), "vm.dirty_bytes" | "vm.dirty_background_bytes")
            || can_override
                && (KEYS.contains(&key.as_str())
                    || (key.starts_with("vm.") || key.starts_with(['*', '?', '[']))
                        && key.contains(['*', '?', '[']))
    })
}

fn collisions(root: &Path, uid: u32) -> io::Result<()> {
    let reject = || {
        io::Error::other(
            "A conflicting VM override or byte-based dirty threshold exists. Review sysctl configuration before staging.",
        )
    };
    let legacy = root.join("etc/sysctl.conf");
    match read_file(&legacy, uid) {
        Ok(data) if conflicts(&data, true) => return Err(reject()),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    for dir in DIRS {
        let base = root.join(dir);
        let entries = match fs::read_dir(&base) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !trusted(&fs::metadata(&base)?, uid) {
            return Err(reject());
        }
        for (i, entry) in entries.enumerate() {
            if i >= 1024 {
                return Err(reject());
            }
            let entry = entry?;
            let name = entry.file_name();
            if !name.as_bytes().ends_with(b".conf") {
                continue;
            }
            let path = entry.path();
            if entry.file_type()?.is_symlink() {
                let target = path.canonicalize()?;
                if target == Path::new("/dev/null") || target == legacy {
                    continue;
                }
                return Err(reject());
            }
            if name.as_bytes() == NAME.as_bytes()
                || conflicts(&read_file(&path, uid)?, name.as_bytes() >= NAME.as_bytes())
            {
                return Err(reject());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_owned_file_only_and_no_foreign_edits() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let base = root.join("etc/sysctl.d");
        fs::create_dir_all(&base).unwrap();
        let foreign = base.join("60-os.conf");
        fs::write(&foreign, "vm.swappiness=80\n").unwrap();
        let uid = unsafe { libc::geteuid() };
        let late = base.join("99-local.conf");
        fs::write(&late, "-vm/page-cluster=8\n").unwrap();
        assert!(Operation::Stage.apply_in(root, uid).is_err());
        assert!(!base.join(NAME).exists());
        fs::remove_file(late).unwrap();
        Operation::Stage.apply_in(root, uid).unwrap();
        let own = base.join(NAME);
        assert_eq!(fs::read_to_string(&own).unwrap(), CONFIG);
        assert!(Operation::Stage.apply_in(root, uid).is_err());
        fs::write(&own, "# external change\n").unwrap();
        assert!(Operation::Rollback.apply_in(root, uid).is_err());
        assert_eq!(fs::read_to_string(&own).unwrap(), "# external change\n");
        fs::write(&own, CONFIG).unwrap();
        Operation::Rollback.apply_in(root, uid).unwrap();
        assert!(!own.exists());
        assert_eq!(fs::read_to_string(foreign).unwrap(), "vm.swappiness=80\n");
    }

    #[test]
    fn recognizes_wildcards_and_byte_based_conflicts() {
        assert!(conflicts("vm.* = 100", true));
        assert!(conflicts("vm/dirty_background_bytes = 4096", false));
        assert!(!conflicts("# vm.dirty_ratio = 25", true));
        assert!(!conflicts("kernel.example=1", true));
    }
}
