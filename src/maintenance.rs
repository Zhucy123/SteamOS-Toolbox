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
    sync::{Arc, OnceLock},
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
    // The preview worker and the immutable pending request share the same identity.
    // A fresh backup of the same game must require a fresh confirmation.
    reviewed_backup: Arc<OnceLock<Receipt>>,
}

/// Reuse Steam's library list for one read-only scan. File operations always
/// rediscover the libraries separately before changing any data.
pub struct UsageScan(std::collections::BTreeSet<PathBuf>);

impl UsageScan {
    pub fn discover() -> Self {
        Self(cache::libraries().0)
    }

    pub fn size(&self, request: &Request, stopped: impl Fn() -> bool) -> io::Result<cache::Size> {
        if !self.0.contains(&request.library) || request.library.canonicalize()? != request.library
        {
            return Err(io::Error::other("Steam library is no longer accessible."));
        }
        request.measure_until(stopped)
    }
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
            reviewed_backup: Default::default(),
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

    /// Read-only desktop preflight. Do not create parents, locks or receipts here.
    pub fn preview_move(&self) -> io::Result<(PathBuf, PathBuf)> {
        self.check_library()?;
        safe_fs::require_steam_closed()
            .map_err(|e| io::Error::new(io::ErrorKind::ResourceBusy, e))?;
        self.move_paths()
    }

    pub fn preview_purge(&self) -> io::Result<PathBuf> {
        self.check_library()?;
        safe_fs::require_steam_closed()
            .map_err(|e| io::Error::new(io::ErrorKind::ResourceBusy, e))?;
        self.verified_purge_path(&real_dir(&self.library)?)
    }

    fn verified_purge_path(&self, library: &fs::Metadata) -> io::Result<PathBuf> {
        if self.op != Operation::Purge {
            return Err(io::Error::other("Expected a backup deletion request."));
        }
        let parent = self.library.join(self.kind.backups());
        check_backup_parent(&parent, library)?;
        let backup = parent.join(self.app_id.to_string());
        let current = real_dir(&backup)?;
        ensure_same_disk(&current, library)?;
        reject_mounts(&backup, &[&self.library.join(self.kind.active()), &parent])?;
        let marker = parent.join(format!(".{}.toolbox-receipt.json", self.app_id));
        let expected = self.identity(&current);
        if expected.born.is_none() || read_receipt(&marker)?.as_ref() != Some(&expected) {
            return Err(io::Error::other(
                "Only a verified Toolbox backup on a filesystem with creation times can be deleted. Restore and back up older copies again first.",
            ));
        }
        if self.reviewed_backup.get_or_init(|| expected.clone()) != &expected {
            return Err(io::Error::other(
                "The selected backup changed. Preview it again.",
            ));
        }
        verify_purge_tree(&backup, current.dev())?;
        verify_identity(&backup, &expected)?;
        Ok(backup)
    }

    fn move_paths(&self) -> io::Result<(PathBuf, PathBuf)> {
        let (from, to) = match self.op {
            Operation::Backup => (self.kind.active(), self.kind.backups()),
            Operation::Restore => (self.kind.backups(), self.kind.active()),
            Operation::Purge => return Err(io::Error::other("Expected backup or restore.")),
        };
        let library = real_dir(&self.library)?;
        let id = self.app_id.to_string();
        let source = self.library.join(from);
        let destination = self.library.join(to);
        ensure_same_disk(&real_dir(&source)?, &library)?;
        if path_exists(&destination)? {
            ensure_same_disk(&real_dir(&destination)?, &library)?;
        }
        let current = real_dir(&source.join(&id))?;
        ensure_same_disk(&current, &library)?;
        reject_mounts(&source.join(&id), &[&source, &destination])?;
        if path_exists(&destination.join(&id))? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "The destination already exists. Nothing will be overwritten.",
            ));
        }
        if self.op == Operation::Restore {
            self.check_restore(
                &source.join(format!(".{id}.toolbox-receipt.json")),
                &self.identity(&current),
            )?;
        }
        Ok((source.join(&id), destination.join(id)))
    }

    fn identity(&self, current: &fs::Metadata) -> Receipt {
        Receipt {
            version: 1,
            kind: self.kind,
            app_id: self.app_id,
            inode: current.ino(),
            born: birth(current),
        }
    }

    fn check_restore(&self, marker: &Path, expected: &Receipt) -> io::Result<()> {
        match read_receipt(marker)? {
            Some(found) if &found == expected => Ok(()),
            // Legacy shader backups are restorable but never eligible for deletion.
            None if self.kind == Kind::Shader => Ok(()),
            _ => Err(io::Error::other(
                "This backup does not match its Toolbox receipt.",
            )),
        }
    }

    pub fn execute(&self) -> io::Result<PathBuf> {
        if unsafe { libc::geteuid() } == 0 {
            return Err(io::Error::other(
                "Run Steam maintenance as the current desktop user, not root.",
            ));
        }
        self.check_library()?;
        safe_fs::require_steam_closed()?;
        self.run()
    }

    fn check_library(&self) -> io::Result<()> {
        let candidate = self.library.canonicalize()?;
        if candidate != self.library || !cache::libraries().0.contains(&candidate) {
            return Err(io::Error::other(
                "Choose a canonical steamapps path from the Steam caches report.",
            ));
        }
        Ok(())
    }

    /// Logical file sizes, including skipped entries. Never starts a maintenance transaction.
    pub fn usage(&self) -> io::Result<cache::Size> {
        self.check_library()?;
        self.measure()
    }

    fn measure(&self) -> io::Result<cache::Size> {
        self.measure_until(|| false)
    }

    fn measure_until(&self, stopped: impl Fn() -> bool) -> io::Result<cache::Size> {
        let library = real_dir(&self.library)?;
        let parent = self.library.join(if self.op == Operation::Backup {
            self.kind.active()
        } else {
            self.kind.backups()
        });
        ensure_same_disk(&real_dir(&parent)?, &library)?;
        let root = parent.join(self.app_id.to_string());
        ensure_same_disk(&real_dir(&root)?, &library)?;
        reject_mounts(&root, &[&parent])?;
        Ok(cache::tree_size_until(&root, stopped))
    }

    fn run(&self) -> io::Result<PathBuf> {
        let library = real_dir(&self.library)?;
        let _lock = lock(&self.library)?;
        let active_parent = self.library.join(self.kind.active());
        let backup_parent = self.library.join(self.kind.backups());
        let id = self.app_id.to_string();
        let marker = backup_parent.join(format!(".{id}.toolbox-receipt.json"));
        if self.op == Operation::Purge {
            let backup = self.verified_purge_path(&library)?;
            // Linux Rust uses fd-relative traversal and does not follow nested symbolic links.
            fs::remove_dir_all(&backup)?;
            remove_marker(&marker)?;
            return Ok(backup);
        }
        if self.op == Operation::Backup {
            match fs::DirBuilder::new().mode(0o700).create(&backup_parent) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        check_backup_parent(&backup_parent, &library)?;
        if self.op == Operation::Restore {
            match fs::create_dir(&active_parent) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        ensure_same_disk(&real_dir(&active_parent)?, &library)?;
        let active = active_parent.join(&id);
        let backup = backup_parent.join(&id);
        let source = if self.op == Operation::Backup {
            &active
        } else {
            &backup
        };
        let current = real_dir(source)?;
        ensure_same_disk(&current, &library)?;
        reject_mounts(source, &[&active_parent, &backup_parent])?;
        let expected = self.identity(&current);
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
                self.check_restore(&marker, &expected)?;
                safe_fs::rename_new(&backup, &active)?;
                verify_identity(&active, &expected)?;
                remove_marker(&marker)?;
                Ok(active)
            }
            Operation::Purge => unreachable!("purge handled before moving directories"),
        }
    }
}

fn check_backup_parent(parent: &Path, library: &fs::Metadata) -> io::Result<()> {
    let meta = real_dir(parent)?;
    ensure_same_disk(&meta, library)?;
    if meta.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "Other users can write this backup directory.",
        ));
    }
    Ok(())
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

// A picker is only a suggestion. Request::execute rechecks the library,
// receipt, identity, Steam state and mount points before making changes.
fn directory_ids(path: &Path) -> Vec<u32> {
    let mut ids = Vec::new();
    if real_dir(path).is_ok()
        && let Ok(entries) = fs::read_dir(path)
    {
        for entry in entries.take(2048).flatten() {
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
    ids
}

pub fn parked_ids(library: &Path) -> [(Vec<u32>, bool); 2] {
    [Kind::Shader, Kind::Compat].map(|kind| {
        let mut ids = directory_ids(&library.join(kind.backups()));
        let more = ids.len() > 24;
        ids.truncate(24);
        (ids, more)
    })
}

#[derive(Default)]
pub struct CacheTargets {
    pub shaders: Vec<String>,
    pub shader_backups: Vec<String>,
    pub prefixes: Vec<String>,
    pub prefix_backups: Vec<String>,
}

impl CacheTargets {
    pub fn discover() -> Self {
        let mut targets = Self::default();
        for library in cache::libraries().0 {
            targets.add_library(&library);
        }
        targets
    }

    fn add_library(&mut self, library: &Path) {
        let Some(path) = library
            .to_str()
            .filter(|s| !s.chars().any(char::is_control))
        else {
            return;
        };
        for (dir, choices) in [
            (Kind::Shader.active(), &mut self.shaders),
            (Kind::Shader.backups(), &mut self.shader_backups),
            (Kind::Compat.active(), &mut self.prefixes),
            (Kind::Compat.backups(), &mut self.prefix_backups),
        ] {
            choices.extend(
                directory_ids(&library.join(dir))
                    .into_iter()
                    .take(512usize.saturating_sub(choices.len()))
                    .map(|id| format!("{id}@{path}")),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn picker_separates_backups_and_does_not_authorize_save_deletion() {
        let home = tempfile::tempdir().unwrap();
        let library = home.path().join("steamapps");
        for entry in [
            "shadercache/123",
            "shadercache/0001",
            "compatdata/42",
            ".steamos-toolbox-compat-backups/7",
        ] {
            fs::create_dir_all(library.join(entry)).unwrap();
        }
        symlink(
            library.join("compatdata/42"),
            library.join("shadercache/99"),
        )
        .unwrap();
        let mut choices = CacheTargets::default();
        choices.add_library(&library);
        assert_eq!(choices.shaders, [format!("123@{}", library.display())]);
        assert!(choices.shader_backups.is_empty());
        assert_eq!(choices.prefixes, [format!("42@{}", library.display())]);
        let backup = &choices.prefix_backups[0];
        assert!(Request::parse("compat-restore", backup).is_ok());
        assert!(Request::parse("compat-purge", backup).is_err());
    }

    #[test]
    fn sizes_follow_the_selected_directory_without_creating_a_backup() {
        let home = tempfile::tempdir().unwrap();
        let lib = home.path().join("steamapps");
        let active = lib.join("shadercache/17");
        fs::create_dir_all(&active).unwrap();
        fs::write(active.join("cache"), [0u8; 1024]).unwrap();
        symlink("/dev/null", active.join("link")).unwrap();
        let size = req(&lib, "shader-backup").measure().unwrap();
        assert_eq!((size.bytes, size.skipped), (1024, 1));
        assert!(!lib.join(Kind::Shader.backups()).exists());
        assert!(req(&lib, "shader-restore").measure().is_err());
    }

    #[test]
    fn move_preview_is_read_only_and_rejects_conflicts_and_missing_receipts() {
        let home = tempfile::tempdir().unwrap();
        let lib = home.path().join("steamapps");
        let active = lib.join("compatdata/17");
        let parked = lib.join(Kind::Compat.backups()).join("17");
        fs::create_dir_all(&active).unwrap();
        let request = req(&lib, "compat-backup");
        assert_eq!(
            request.move_paths().unwrap(),
            (active.clone(), parked.clone())
        );
        assert_eq!(fs::read_dir(&lib).unwrap().count(), 1);
        fs::create_dir_all(&parked).unwrap();
        assert_eq!(
            request.move_paths().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        fs::remove_dir(&active).unwrap();
        assert!(req(&lib, "compat-restore").move_paths().is_err());
        assert!(parked.is_dir() && !active.exists());
    }

    fn req(lib: &Path, op: &str) -> Request {
        Request::parse(op, &format!("17@{}", lib.display())).unwrap()
    }

    #[test]
    fn usage_batch_is_read_only_and_confined_to_the_discovered_library() {
        let home = tempfile::tempdir().unwrap();
        let lib = home.path().join("primary/steamapps");
        let other = home.path().join("secondary/steamapps");
        for root in [&lib, &other] {
            fs::create_dir_all(root.join("shadercache/17")).unwrap();
            fs::write(root.join("shadercache/17/cache"), b"123").unwrap();
        }
        let scan = UsageScan([lib.canonicalize().unwrap()].into_iter().collect());
        let request = req(&lib, "shader-backup");
        assert!(scan.size(&req(&other, "shader-backup"), || false).is_err());
        assert_eq!(scan.size(&request, || false).unwrap().bytes, 3);
        assert_eq!(scan.size(&request, || true).unwrap().skipped, 1);
        assert_eq!(fs::read_dir(&lib).unwrap().count(), 1);
    }

    #[test]
    fn purge_preview_is_read_only_and_bound_to_the_reviewed_directory() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("steamapps");
        let active = lib.join("shadercache/17");
        fs::create_dir_all(&active).unwrap();
        fs::write(active.join("file"), "first").unwrap();
        let backup = req(&lib, "shader-backup").run().unwrap();
        let lock = lib.join(".steamos-toolbox-cache.lock");
        fs::remove_file(&lock).unwrap();
        let request = req(&lib, "shader-purge");
        let preview = request.clone();
        assert_eq!(
            preview
                .verified_purge_path(&real_dir(&lib).unwrap())
                .unwrap(),
            backup
        );
        assert!(!lock.exists());
        assert_eq!(fs::read_to_string(backup.join("file")).unwrap(), "first");
        req(&lib, "shader-restore").run().unwrap();
        fs::rename(&active, active.with_file_name("old")).unwrap();
        fs::create_dir(&active).unwrap();
        fs::write(active.join("file"), "second").unwrap();
        req(&lib, "shader-backup").run().unwrap();
        assert!(request.run().is_err());
        assert_eq!(fs::read_to_string(backup.join("file")).unwrap(), "second");
        req(&lib, "shader-purge").run().unwrap();
        assert!(!backup.exists());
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
