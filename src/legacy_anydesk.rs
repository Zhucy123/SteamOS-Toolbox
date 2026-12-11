//! Reversible retirement of the legacy Toolbox's user-local AnyDesk deployment.
use crate::{maintenance, safe_fs};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
};

const STORE: &str = ".steamos-toolbox-anydesk";
const RECEIPT: &str = "legacy-toolbox-v1.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Park,
    Restore,
}

impl Request {
    pub fn describe(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::Park, false) => {
                "先退出 AnyDesk。仅将旧工具箱的当前用户便携版程序目录原样移出，可恢复。快捷方式和命令链接不变，移出期间不可用。不处理配置、Flatpak 或系统软件包。"
            }
            (Self::Park, true) => {
                "Quit AnyDesk first. Park only the old Toolbox's user-local portable program directory. Existing shortcuts and command links stay in place and will not work until restored. Settings, Flatpak, and system packages are untouched."
            }
            (Self::Restore, false) => {
                "仅恢复本工具箱移出的旧版 AnyDesk 目录，不覆盖已有安装。不启动应用，不改快捷方式或配置。"
            }
            (Self::Restore, true) => {
                "Restore only the old AnyDesk directory parked by the Toolbox, without overwriting an installation. This does not start the app or change shortcuts or settings."
            }
        }
    }

    pub fn execute(self) -> io::Result<String> {
        let uid = unsafe { libc::geteuid() };
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| invalid("HOME is unavailable."))?;
        if uid == 0 || !home.is_absolute() || home.canonicalize()? != home {
            return Err(invalid("Use a regular desktop user with a canonical HOME."));
        }
        self.apply(&home, uid, Path::new("/proc"))
            .map(|path| path.display().to_string())
    }

    fn apply(self, home: &Path, uid: u32, procfs: &Path) -> io::Result<PathBuf> {
        let local = home.join(".local");
        let share = local.join("share");
        for path in [home, local.as_path(), share.as_path()] {
            directory(path, uid, false)?;
        }
        let share_fd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&share)?;
        if unsafe { libc::flock(share_fd.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let active = share.join("anydesk");
        let store = share.join(STORE);
        match directory(&store, uid, true) {
            Ok(_) => (),
            Err(e) if self == Self::Park && e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let parked = store.join("anydesk");
        let (from, to) = if self == Self::Park {
            (&active, &parked)
        } else {
            (&parked, &active)
        };
        require_absent(to)?;
        let expected = if self == Self::Restore {
            Some(read_receipt(&store.join(RECEIPT), uid)?)
        } else {
            None
        };
        let identity = locate(from, uid, share_fd.metadata()?.dev())?;
        if expected.is_some_and(|expected| expected != identity) {
            return Err(invalid("The parked program does not match its receipt."));
        }
        if self == Self::Park {
            verify_legacy_links(home, &active, uid)?;
        }
        require_stopped(procfs, uid, from, &identity)?;
        if self == Self::Park {
            match fs::DirBuilder::new().mode(0o700).create(&store) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
        }
        let store_meta = directory(&store, uid, true)?;
        if store_meta.dev() != identity.dev {
            return Err(invalid(
                "The private archive must be on the installation filesystem.",
            ));
        }
        maintenance::reject_mounts(from, &[&store])?;
        maintenance::reject_mounts(to, &[])?;
        let store_fd = File::open(&store)?;
        // Create/update the receipt before parking so a completed rename is recoverable.
        // The receipt is a local identity record, not publisher verification.
        let receipt = store.join(RECEIPT);
        match read_receipt(&receipt, uid) {
            Ok(existing) if existing == identity => (),
            Ok(_) if self == Self::Restore => {
                return Err(invalid("The parked program does not match its receipt."));
            }
            Err(e) if self == Self::Restore || e.kind() != io::ErrorKind::NotFound => {
                return Err(e);
            }
            _ => {
                let mut draft = tempfile::NamedTempFile::new_in(&store)?;
                serde_json::to_writer(draft.as_file_mut(), &identity).map_err(io::Error::other)?;
                draft.as_file().sync_all()?;
                draft.persist(&receipt).map_err(|error| error.error)?;
                store_fd.sync_all()?;
                share_fd.sync_all()?;
            }
        }
        if locate(from, uid, identity.dev)? != identity {
            return Err(invalid("The installation changed during the preflight."));
        }
        require_stopped(procfs, uid, from, &identity)?;
        maintenance::reject_mounts(from, &[&store])?;
        maintenance::reject_mounts(to, &[])?;
        safe_fs::rename_new(from, to)?;
        store_fd
            .sync_all()
            .and_then(|()| share_fd.sync_all())
            .map_err(|e| {
                io::Error::other(format!(
                    "Moved to {} but could not sync the directories: {e}",
                    to.display()
                ))
            })?;
        Ok(to.clone())
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::other(message)
}

fn require_absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "The destination already exists and will not be overwritten.",
        )),
    }
}

fn directory(path: &Path, uid: u32, private: bool) -> io::Result<Metadata> {
    let meta = fs::symlink_metadata(path)?;
    let mask = if private { 0o077 } else { 0o022 };
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & mask != 0 {
        return Err(invalid(
            "The directory is not an owned, non-symlink location with safe permissions.",
        ));
    }
    Ok(meta)
}

fn regular(path: &Path, uid: u32) -> io::Result<(File, Metadata)> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = f.metadata()?;
    if !meta.is_file() || meta.uid() != uid || meta.nlink() != 1 || meta.mode() & 0o6022 != 0 {
        return Err(invalid(
            "An expected AnyDesk file is not an ordinary owned file.",
        ));
    }
    Ok((f, meta))
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Identity {
    format: u8,
    dev: u64,
    dir: u64,
    program: u64,
}

fn locate(path: &Path, uid: u32, dev: u64) -> io::Result<Identity> {
    let dir = directory(path, uid, false)?;
    // This inode number is reserved for Btrfs subvolume roots. Keep the
    // legacy operation to ordinary application directories.
    if dir.dev() != dev || dir.ino() == 256 {
        return Err(invalid(
            "The installation is not an ordinary directory on the expected filesystem.",
        ));
    }
    maintenance::reject_mounts(path, &[])?;
    let (mut f, meta) = regular(&path.join("anydesk"), uid)?;
    let mut hdr = [0; 20];
    f.read_exact(&mut hdr)?;
    if meta.dev() != dev
        || meta.mode() & 0o100 == 0
        || &hdr[..7] != b"\x7fELF\x02\x01\x01"
        || !matches!(u16::from_le_bytes([hdr[16], hdr[17]]), 2 | 3)
        || hdr[18..20] != [62, 0]
    {
        return Err(invalid(
            "The expected x86_64 AnyDesk executable was not found.",
        ));
    }
    Ok(Identity {
        format: 1,
        dev,
        dir: dir.ino(),
        program: meta.ino(),
    })
}

fn read_receipt(path: &Path, uid: u32) -> io::Result<Identity> {
    let (f, m) = regular(path, uid)?;
    if m.mode() & 0o077 != 0 || m.len() > 1024 {
        return Err(invalid("Invalid private AnyDesk receipt."));
    }
    let identity: Identity = serde_json::from_reader(f.take(1025)).map_err(io::Error::other)?;
    if identity.format != 1 {
        return Err(invalid("Unsupported AnyDesk receipt."));
    }
    Ok(identity)
}

fn verify_legacy_links(home: &Path, path: &Path, uid: u32) -> io::Result<()> {
    let bin = home.join(".local/bin");
    let desktop = home.join("Desktop");
    directory(&bin, uid, false)?;
    directory(&desktop, uid, false)?;
    let program = path.join("anydesk");
    let link = bin.join("anydesk");
    let m = fs::symlink_metadata(&link)?;
    if m.uid() != uid || !m.is_symlink() || fs::read_link(&link)? != program {
        return Err(invalid("No matching legacy Toolbox AnyDesk command link."));
    }
    let (f, m) = regular(&desktop.join("AnyDesk.desktop"), uid)?;
    let source = format!(
        "[Desktop Entry]\nName=AnyDesk\nExec={}\nIcon={}\nType=Application\nCategories=Network;RemoteAccess;\n",
        program
            .to_str()
            .ok_or_else(|| invalid("Invalid legacy launcher path."))?,
        path.join("icons/hicolor/256x256/apps/anydesk.png")
            .to_str()
            .ok_or_else(|| invalid("Invalid legacy icon path."))?,
    );
    let mut bytes = Vec::new();
    f.take(4097).read_to_end(&mut bytes)?;
    if bytes != source.as_bytes() || m.mode() & 0o100 == 0 {
        return Err(invalid(
            "No matching legacy Toolbox AnyDesk desktop launcher.",
        ));
    }
    Ok(())
}

fn require_stopped(procfs: &Path, uid: u32, root: &Path, id: &Identity) -> io::Result<()> {
    let running =
        || invalid("A portable AnyDesk process may still be active. Quit AnyDesk and retry.");
    for item in fs::read_dir(procfs)? {
        let item = item?;
        let name = item.file_name();
        if !name.as_encoded_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let folder = item.path();
        let proc_uid = match fs::symlink_metadata(&folder) {
            Ok(m) => m.uid(),
            Err(e) if vanished(&e) => continue,
            Err(e) => return Err(e),
        };
        if proc_uid != uid {
            // Non-dumpable processes can appear root-owned in procfs. Check
            // status only for a matching process name, never its arguments.
            match fs::read_to_string(folder.join("comm")) {
                Ok(name) if name.trim().to_ascii_lowercase().starts_with("anydesk") => {}
                Ok(_) => continue,
                Err(e) if vanished(&e) || e.kind() == io::ErrorKind::PermissionDenied => continue,
                Err(e) => return Err(e),
            }
            match fs::read_to_string(folder.join("status")) {
                Ok(status)
                    if status
                        .lines()
                        .find_map(|line| line.strip_prefix("Uid:"))
                        .is_some_and(|uids| {
                            uids.split_ascii_whitespace()
                                .take(2)
                                .any(|number| number.parse::<u32>() == Ok(uid))
                        }) =>
                {
                    return Err(running());
                }
                Ok(_) => continue,
                Err(e) if vanished(&e) => continue,
                Err(e) => return Err(e),
            }
        }
        let exe = folder.join("exe");
        match fs::read_link(&exe) {
            Ok(p) if p.starts_with(root) => return Err(running()),
            Ok(_) => {
                if fs::metadata(&exe).is_ok_and(|m| m.dev() == id.dev && m.ino() == id.program) {
                    return Err(running());
                }
            }
            Err(e) if vanished(&e) => (),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                // Some non-dumpable processes cannot be resolved even by their owner.
                // Refuse an unreadable AnyDesk executable, not unrelated applications.
                match fs::read_to_string(folder.join("comm")) {
                    Ok(name) if name.trim().to_ascii_lowercase().starts_with("anydesk") => {
                        return Err(running());
                    }
                    Ok(_) => (),
                    Err(e) if vanished(&e) => (),
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn vanished(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Fixture {
        dir: tempfile::TempDir,
        uid: u32,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let f = Self {
                dir,
                uid: unsafe { libc::geteuid() },
            };
            for rel in [
                ".local/share/anydesk",
                ".local/bin",
                "Desktop",
                "proc",
                ".anydesk",
            ] {
                fs::create_dir_all(f.home().join(rel)).unwrap();
            }
            let path = f.active();
            let mut hdr = vec![0; 64];
            hdr[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
            hdr[16] = 3;
            hdr[18] = 62;
            fs::write(path.join("anydesk"), hdr).unwrap();
            fs::set_permissions(path.join("anydesk"), fs::Permissions::from_mode(0o700)).unwrap();
            fs::write(path.join("original"), b"exact installation contents").unwrap();
            symlink(path.join("anydesk"), f.home().join(".local/bin/anydesk")).unwrap();
            let desktop = f.home().join("Desktop/AnyDesk.desktop");
            fs::write(&desktop, format!(
                "[Desktop Entry]\nName=AnyDesk\nExec={}\nIcon={}\nType=Application\nCategories=Network;RemoteAccess;\n",
                path.join("anydesk").display(),
                path.join("icons/hicolor/256x256/apps/anydesk.png").display()
            )).unwrap();
            fs::set_permissions(desktop, fs::Permissions::from_mode(0o700)).unwrap();
            fs::write(f.home().join(".anydesk/settings"), b"do not touch").unwrap();
            f
        }
        fn home(&self) -> &Path {
            self.dir.path()
        }
        fn active(&self) -> PathBuf {
            self.home().join(".local/share/anydesk")
        }
        fn archive(&self) -> PathBuf {
            self.home().join(".local/share").join(STORE)
        }
        fn op(&self, req: Request) -> io::Result<PathBuf> {
            req.apply(self.home(), self.uid, &self.home().join("proc"))
        }
    }

    #[test]
    fn anydesk_legacy_round_trip_leaves_shortcuts_and_settings_alone() {
        let f = Fixture::new();
        let active = f.active();
        let original = fs::symlink_metadata(&active).unwrap();
        let desktop = f.home().join("Desktop/AnyDesk.desktop");
        let desktop_bytes = fs::read(&desktop).unwrap();
        let link = f.home().join(".local/bin/anydesk");
        let parked = f.op(Request::Park).unwrap();
        assert!(!active.exists());
        assert_eq!(fs::read_link(&link).unwrap(), active.join("anydesk"));
        assert_eq!(fs::read(&desktop).unwrap(), desktop_bytes);
        assert_eq!(
            fs::read(f.home().join(".anydesk/settings")).unwrap(),
            b"do not touch"
        );
        assert_eq!(
            fs::read(parked.join("original")).unwrap(),
            b"exact installation contents"
        );
        assert_eq!(fs::metadata(&parked).unwrap().ino(), original.ino());
        assert!(f.op(Request::Park).is_err());
        fs::create_dir(&active).unwrap();
        assert!(f.op(Request::Restore).is_err());
        fs::remove_dir(&active).unwrap();
        assert_eq!(f.op(Request::Restore).unwrap(), active);
        assert_eq!(fs::metadata(&active).unwrap().ino(), original.ino());
        assert_eq!(f.op(Request::Park).unwrap(), parked);
        assert_eq!(f.op(Request::Restore).unwrap(), active);
    }

    #[test]
    fn anydesk_legacy_refuses_process_custom_or_symlink_and_changed_receipt() {
        let f = Fixture::new();
        let active = f.active();
        let fake_proc = f.home().join("proc/150");
        fs::create_dir(&fake_proc).unwrap();
        symlink(active.join("anydesk"), fake_proc.join("exe")).unwrap();
        assert!(
            f.op(Request::Park)
                .unwrap_err()
                .to_string()
                .contains("still be active")
        );
        assert!(active.exists());
        fs::remove_file(fake_proc.join("exe")).unwrap();
        let desktop = f.home().join("Desktop/AnyDesk.desktop");
        let original = fs::read(&desktop).unwrap();
        fs::write(&desktop, b"custom launcher").unwrap();
        assert!(f.op(Request::Park).is_err());
        assert!(!f.archive().exists());
        fs::write(&desktop, original).unwrap();
        symlink(f.home().join(".anydesk"), f.archive()).unwrap();
        assert!(f.op(Request::Park).is_err());
        assert!(f.op(Request::Restore).is_err());
        fs::remove_file(f.archive()).unwrap();
        let parked = f.op(Request::Park).unwrap();
        let receipt = f.archive().join(RECEIPT);
        let mut id = read_receipt(&receipt, f.uid).unwrap();
        id.program ^= 1;
        fs::write(&receipt, serde_json::to_vec(&id).unwrap()).unwrap();
        assert!(f.op(Request::Restore).is_err());
        assert!(!active.exists());
        assert!(parked.is_dir());
    }
}
