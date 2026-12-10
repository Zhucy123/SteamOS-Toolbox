//! Per-game cache operations confined to a discovered Steam library.
use crate::{cache, safe_fs};
use serde::{Deserialize, Serialize};
use std::{
    ffi::{CString, OsStr},
    fs, io,
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Shader,
    Compat,
}

impl Kind {
    const fn active(self) -> &'static str {
        match self {
            Self::Shader => "shadercache",
            Self::Compat => "compatdata",
        }
    }

    const fn backups(self) -> &'static str {
        match self {
            Self::Shader => ".steamos-toolbox-shader-backups",
            Self::Compat => ".steamos-toolbox-compat-backups",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    Backup,
    Restore,
    Purge,
}

#[derive(Debug, Clone)]
pub struct Request {
    library: PathBuf,
    app_id: u32,
    kind: Kind,
    op: Operation,
}

impl Request {
    pub fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        let (kind, op) = match op {
            "shader-backup" => (Kind::Shader, Operation::Backup),
            "shader-restore" => (Kind::Shader, Operation::Restore),
            "shader-purge" => (Kind::Shader, Operation::Purge),
            "compat-backup" => (Kind::Compat, Operation::Backup),
            "compat-restore" => (Kind::Compat, Operation::Restore),
            "compat-purge" => (Kind::Compat, Operation::Purge),
            _ => return Err("Unknown Steam cache action."),
        };
        let Some((id, raw)) = target.split_once('@') else {
            return Err("Use APP_ID@/absolute/path/to/steamapps.");
        };
        let id = if kind == Kind::Compat && op == Operation::Purge {
            id.strip_suffix("#DELETE-SAVES").ok_or(
                "Permanently deleting a prefix may erase local saves. Use APP_ID#DELETE-SAVES@/absolute/path/to/steamapps.",
            )?
        } else {
            id
        };
        let app_id = id
            .parse::<u32>()
            .ok()
            .filter(|id| *id != 0)
            .ok_or("Invalid numeric Steam app ID.")?;
        if app_id.to_string() != id {
            return Err("Use a plain numeric Steam app ID.");
        }
        let library = PathBuf::from(raw);
        if !library.is_absolute()
            || library.file_name().is_none_or(|name| name != "steamapps")
            || raw.chars().any(char::is_control)
        {
            return Err("Choose a discovered absolute steamapps path.");
        }
        Ok(Self {
            library,
            app_id,
            kind,
            op,
        })
    }

    pub fn describe(&self, en: bool) -> String {
        let instruction = match (self.kind, self.op, en) {
            (Kind::Shader, Operation::Backup, true) => {
                "Move the shader cache to a reversible backup in this library. No space is freed yet; compatdata is untouched. Quit Steam first."
            }
            (Kind::Shader, Operation::Backup, false) => {
                "把着色器缓存移到同一游戏库的备份。可恢复，暂不释放空间，也不会碰兼容前缀。请先退出 Steam。"
            }
            (Kind::Shader, Operation::Restore, true) => {
                "Restore the shader cache without overwriting a new cache. Quit Steam first."
            }
            (Kind::Shader, Operation::Restore, false) => {
                "恢复着色器缓存，不覆盖 Steam 新建的缓存。请先退出 Steam。"
            }
            (Kind::Shader, Operation::Purge, true) => {
                "Permanently delete only this Toolbox-verified shader backup to reclaim its storage. This cannot be undone. The active cache and compatdata are not touched. Quit Steam first."
            }
            (Kind::Shader, Operation::Purge, false) => {
                "永久删除此游戏经工具箱验证的着色器备份以释放空间，不可撤销。不碰活动缓存或兼容前缀。请先退出 Steam。"
            }
            (Kind::Compat, Operation::Backup, true) => {
                "Move the whole Proton prefix to a reversible backup. Local saves or settings may be inside. While parked, the game cannot use those files; Steam may generate a fresh prefix. Quit Steam first."
            }
            (Kind::Compat, Operation::Backup, false) => {
                "移出整个 Proton 前缀并保留备份，里面可能有本地存档、设置。移出期间游戏不能读取这些文件，Steam 可能生成新前缀。请先退出 Steam。"
            }
            (Kind::Compat, Operation::Restore, true) => {
                "Restore the original Proton prefix, including local saves and settings, without overwriting a new prefix. Quit Steam first."
            }
            (Kind::Compat, Operation::Restore, false) => {
                "恢复原 Proton 前缀（含其中的本地存档与设置），不覆盖新前缀。请先退出 Steam。"
            }
            (Kind::Compat, Operation::Purge, true) => {
                "Permanently delete only this verified, parked Proton prefix. This can erase local game saves, settings and mods with no undo. The active prefix is not touched. Quit Steam first."
            }
            (Kind::Compat, Operation::Purge, false) => {
                "永久删除此游戏已验证的 Proton 备份前缀，可能丢失其中的本地存档、设置和模组，且不可撤销。不碰活动前缀。请先退出 Steam。"
            }
        };
        format!(
            "{instruction}\n\n{}@{}",
            self.app_id,
            self.library.display()
        )
    }

    pub fn execute(&self) -> io::Result<PathBuf> {
        if unsafe { libc::geteuid() } == 0 {
            return Err(io::Error::other(
                "Run Steam maintenance as the current desktop user, not root.",
            ));
        }
        let candidate = self.library.canonicalize()?;
        if candidate != self.library || !cache::libraries().0.contains(&candidate) {
            return Err(io::Error::other(
                "Choose a canonical steamapps path from the Steam caches report.",
            ));
        }
        safe_fs::require_steam_closed()?;
        self.run()
    }

    fn run(&self) -> io::Result<PathBuf> {
        let library = real_dir(&self.library)?;
        let _lock = lock(&self.library)?;
        let active_parent = self.library.join(self.kind.active());
        let backup_parent = self.library.join(self.kind.backups());
        let id = self.app_id.to_string();
        if self.op == Operation::Backup {
            match fs::DirBuilder::new().mode(0o700).create(&backup_parent) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        let backup_meta = real_dir(&backup_parent)?;
        ensure_same_disk(&backup_meta, &library)?;
        if backup_meta.mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "Other users can write this backup directory.",
            ));
        }
        if self.op != Operation::Purge {
            if self.op == Operation::Restore {
                match fs::create_dir(&active_parent) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
            }
            ensure_same_disk(&real_dir(&active_parent)?, &library)?;
        }
        let active = active_parent.join(&id);
        let backup = backup_parent.join(&id);
        let marker = backup_parent.join(format!(".{id}.toolbox-receipt.json"));
        let source = if self.op == Operation::Backup {
            &active
        } else {
            &backup
        };
        let current = real_dir(source)?;
        ensure_same_disk(&current, &library)?;
        reject_mounts(source, &[&active_parent, &backup_parent])?;
        let expected = Receipt {
            version: 1,
            kind: self.kind,
            app_id: self.app_id,
            inode: current.ino(),
            born: birth(&current),
        };
        match self.op {
            Operation::Backup => {
                // Write the receipt first: crashes never leave an unverifiable new backup.
                // A receipt left by an interrupted move can only be reused for the same directory.
                if path_exists(&backup)? {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "A backup already exists.",
                    ));
                }
                match read_receipt(&marker)? {
                    None => write_receipt(&marker, &expected)?,
                    Some(existing) if existing == expected => {}
                    Some(_) => {
                        return Err(io::Error::other(
                            "An unrelated backup receipt exists. No files were moved.",
                        ));
                    }
                }
                safe_fs::rename_new(&active, &backup)?;
                verify_identity(&backup, &expected)?;
                Ok(backup)
            }
            Operation::Restore => {
                match read_receipt(&marker)? {
                    Some(found) if found == expected => {}
                    // Release history: old shader backups can still be restored, never purged.
                    None if self.kind == Kind::Shader => {}
                    _ => {
                        return Err(io::Error::other(
                            "This backup does not match its Toolbox receipt.",
                        ));
                    }
                }
                safe_fs::rename_new(&backup, &active)?;
                verify_identity(&active, &expected)?;
                remove_marker(&marker)?;
                Ok(active)
            }
            Operation::Purge => {
                if expected.born.is_none() || read_receipt(&marker)? != Some(expected.clone()) {
                    return Err(io::Error::other(
                        "Only a verified Toolbox backup on a filesystem with creation times can be deleted. Restore and back up older copies again first.",
                    ));
                }
                verify_identity(&backup, &expected)?;
                verify_purge_tree(&backup, current.dev())?;
                // Linux Rust uses fd-relative traversal and does not follow nested symbolic links.
                fs::remove_dir_all(&backup)?;
                remove_marker(&marker)?;
                Ok(backup)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Receipt {
    version: u32,
    kind: Kind,
    app_id: u32,
    inode: u64,
    born: Option<(u64, u32)>,
}

fn path_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn real_dir(path: &Path) -> io::Result<fs::Metadata> {
    let info = fs::symlink_metadata(path)?;
    if !info.is_dir() || info.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::other(
            "Expected a real directory owned by the current user, not a symbolic link.",
        ));
    }
    Ok(info)
}

fn ensure_same_disk(info: &fs::Metadata, library: &fs::Metadata) -> io::Result<()> {
    if info.dev() != library.dev() {
        return Err(io::Error::other(
            "The selected directory is on another filesystem.",
        ));
    }
    Ok(())
}

fn lock(library: &Path) -> io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(library.join(".steamos-toolbox-cache.lock"))?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.nlink() != 1
        || meta.mode() & 0o022 != 0
    {
        return Err(io::Error::other("Invalid cache lock file."));
    }
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "Another cache operation is already in progress in this library.",
        ));
    }
    Ok(file)
}

fn read_receipt(path: &Path) -> io::Result<Option<Receipt>> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.nlink() != 1
        || meta.mode() & 0o022 != 0
    {
        return Err(io::Error::other("Invalid backup receipt file."));
    }
    let mut data = Vec::new();
    file.take(1025).read_to_end(&mut data)?;
    if data.len() > 1024 {
        return Err(io::Error::other("Oversized backup receipt."));
    }
    serde_json::from_slice(&data)
        .map(Some)
        .map_err(io::Error::other)
}

fn write_receipt(path: &Path, receipt: &Receipt) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    let result = (|| {
        let data = serde_json::to_vec(receipt).map_err(io::Error::other)?;
        file.write_all(&data)?;
        file.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

fn remove_marker(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn birth(meta: &fs::Metadata) -> Option<(u64, u32)> {
    meta.created()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|time| (time.as_secs(), time.subsec_nanos()))
}

fn verify_identity(path: &Path, expected: &Receipt) -> io::Result<()> {
    let meta = real_dir(path)?;
    if meta.ino() != expected.inode || birth(&meta) != expected.born {
        return Err(io::Error::other(
            "Cache directory changed concurrently; inspect the library before retrying.",
        ));
    }
    Ok(())
}

fn verify_purge_tree(root: &Path, dev: u64) -> io::Result<()> {
    let name = CString::new(root.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::statfs(name.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let btrfs = unsafe { stat.assume_init() }.f_type == 0x9123_683e;
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let meta = real_dir(&dir)?;
        // The Btrfs subvolume root inode is reserved as 256. Never traverse one.
        if meta.dev() != dev || (btrfs && meta.ino() == 256) {
            return Err(io::Error::other(
                "A mounted filesystem or Btrfs subvolume is present in this backup.",
            ));
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                dirs.push(entry.path());
            }
        }
    }
    Ok(())
}

pub(crate) fn reject_mounts(root: &Path, parents: &[&Path]) -> io::Result<()> {
    let records = fs::read("/proc/self/mountinfo")?;
    if mount_inside(&records, root, parents) {
        return Err(io::Error::other(
            "A mount is present at or inside this cache. Unmount it before proceeding.",
        ));
    }
    Ok(())
}

fn mount_inside(records: &[u8], root: &Path, parents: &[&Path]) -> bool {
    records
        .split(|&b| b == b'\n')
        .filter_map(|line| line.split(|&b| b == b' ').nth(4))
        .any(|field| {
            let mut bytes = Vec::with_capacity(field.len());
            let mut rest = field;
            while let Some((&b, tail)) = rest.split_first() {
                if b == b'\\'
                    && tail.len() >= 3
                    && tail[..3].iter().all(|c| (b'0'..=b'7').contains(c))
                    && tail[0] <= b'3'
                {
                    bytes.push((tail[0] - b'0') * 64 + (tail[1] - b'0') * 8 + (tail[2] - b'0'));
                    rest = &tail[3..];
                } else {
                    bytes.push(b);
                    rest = tail;
                }
            }
            let mount = Path::new(OsStr::from_bytes(&bytes));
            mount.starts_with(root) || parents.contains(&mount)
        })
}

pub fn parked_ids(library: &Path) -> [(Vec<u32>, bool); 2] {
    [Kind::Shader, Kind::Compat].map(|kind| {
        let mut ids = Vec::new();
        let path = library.join(kind.backups());
        if real_dir(&path).is_err() {
            return (ids, false);
        }
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten().take(2048) {
                if let Some(id) = entry.file_name().to_str().and_then(|s| {
                    s.parse::<u32>()
                        .ok()
                        .filter(|n| *n > 0 && n.to_string() == s)
                }) && entry.file_type().is_ok_and(|ty| ty.is_dir())
                {
                    ids.push(id);
                }
            }
        }
        ids.sort_unstable();
        let more = ids.len() > 24;
        ids.truncate(24);
        (ids, more)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn req(lib: &Path, op: &str) -> Request {
        Request::parse(op, &format!("17@{}", lib.display())).unwrap()
    }

    #[test]
    fn shader_backup_restore_and_purge_leave_active_and_compat_data_alone() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("steamapps");
        let cache = lib.join("shadercache/17");
        let saves = lib.join("compatdata/17");
        let peer = lib.join("shadercache/18");
        for path in [&cache, &saves, &peer] {
            fs::create_dir_all(path).unwrap();
        }
        fs::write(saves.join("save"), "preserve").unwrap();
        fs::write(cache.join("blob"), "cached").unwrap();
        let backup = req(&lib, "shader-backup").run().unwrap();
        assert!(!cache.exists());
        assert_eq!(fs::read_to_string(backup.join("blob")).unwrap(), "cached");
        assert_eq!(req(&lib, "shader-restore").run().unwrap(), cache);
        req(&lib, "shader-backup").run().unwrap();
        fs::create_dir(&cache).unwrap();
        fs::write(cache.join("new"), "fresh").unwrap();
        assert!(req(&lib, "shader-restore").run().is_err());
        symlink(&saves, backup.join("saves-link")).unwrap();
        req(&lib, "shader-purge").run().unwrap();
        assert!(!backup.exists());
        assert!(cache.join("new").is_file() && peer.exists());
        assert_eq!(fs::read_to_string(saves.join("save")).unwrap(), "preserve");
    }

    #[test]
    fn compat_preserves_saves_and_normal_wine_links_without_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("steamapps");
        let prefix = lib.join("compatdata/17");
        fs::create_dir_all(prefix.join("pfx/dosdevices")).unwrap();
        fs::write(prefix.join("save"), "original").unwrap();
        symlink("/", prefix.join("pfx/dosdevices/z:")).unwrap();
        let parked = req(&lib, "compat-backup").run().unwrap();
        assert_eq!(
            fs::read_link(parked.join("pfx/dosdevices/z:")).unwrap(),
            Path::new("/")
        );
        assert!(req(&lib, "shader-purge").run().is_err());
        fs::create_dir(&prefix).unwrap();
        assert!(req(&lib, "compat-restore").run().is_err());
        fs::remove_dir(&prefix).unwrap();
        req(&lib, "compat-restore").run().unwrap();
        assert_eq!(fs::read_to_string(prefix.join("save")).unwrap(), "original");
    }

    #[test]
    fn compat_purge_requires_explicit_save_loss_acknowledgment() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("steamapps");
        let prefix = lib.join("compatdata/17");
        fs::create_dir_all(&prefix).unwrap();
        fs::write(prefix.join("original-save"), "retained until purge").unwrap();
        let parked = req(&lib, "compat-backup").run().unwrap();
        assert!(Request::parse("compat-purge", &format!("17@{}", lib.display())).is_err());
        fs::create_dir(&prefix).unwrap();
        fs::write(prefix.join("new-save"), "unrelated").unwrap();
        let purge = Request::parse(
            "compat-purge",
            &format!("17#DELETE-SAVES@{}", lib.display()),
        )
        .unwrap();
        purge.run().unwrap();
        assert!(!parked.exists());
        assert!(prefix.join("new-save").exists());
    }

    #[test]
    fn backup_receipt_identity_guards_deletion_with_legacy_restore() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("steamapps");
        let b = lib.join(Kind::Shader.backups()).join("17");
        fs::create_dir_all(&b).unwrap();
        assert!(req(&lib, "shader-purge").run().is_err());
        req(&lib, "shader-restore").run().unwrap();
        req(&lib, "shader-backup").run().unwrap();
        fs::rename(&b, b.with_file_name("moved")).unwrap();
        fs::create_dir(&b).unwrap();
        assert!(req(&lib, "shader-purge").run().is_err());
        assert!(req(&lib, "shader-restore").run().is_err());
        assert!(b.exists());
    }

    #[test]
    fn rejects_links_invalid_ids_and_bind_mounts_with_escaped_paths() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("steamapps");
        fs::create_dir_all(lib.join("shadercache")).unwrap();
        symlink(dir.path(), lib.join("shadercache/17")).unwrap();
        assert!(req(&lib, "shader-backup").run().is_err());
        assert!(Request::parse("shader-backup", "../x@/sd/steamapps").is_err());
        assert!(Request::parse("shader-backup", "17@/sd/steamapps").is_ok());
        let mounts = br"170 145 8:2 /src /sd/foo\040bar/17/pfx rw - ext4 /dev/sda rw";
        assert!(mount_inside(mounts, Path::new("/sd/foo bar/17"), &[]));
        assert!(!mount_inside(mounts, Path::new("/sd/foo bar/1"), &[]));
    }
}
