//! Bounded, read-only snapshots of EFI or explicitly selected user data.
use super::{DeckyMove, KEY_FILES, child, drafts, file, private};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::{
    collections::BTreeSet,
    ffi::{CString, OsStr},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
};

const MAX_ENTRIES: usize = 4_096;
const MAX_DEPTH: usize = 16;
const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_BYTES: u64 = 256 * 1024 * 1024;
const MANIFEST_LIMIT: u64 = 8 * 1024 * 1024;
pub(super) const MANIFEST: &str = "snapshot-v1.json";
const PAYLOAD: &str = "CLOVER";
const ESP_PAYLOAD: &str = "ESP";
const ESP_MANIFEST: &str = "esp-files-v1.json";

#[derive(Clone, Copy)]
enum Scope {
    Clover,
    Esp,
    Decky { uid: u32 },
}

impl Scope {
    fn payload(self) -> &'static str {
        match self {
            Self::Clover => PAYLOAD,
            Self::Esp => ESP_PAYLOAD,
            Self::Decky { .. } => "DeckyState",
        }
    }
    fn manifest(self) -> &'static str {
        match self {
            Self::Clover => MANIFEST,
            Self::Esp => ESP_MANIFEST,
            Self::Decky { .. } => "decky-state-v1.json",
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    file: Option<FileInfo>,
}
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileInfo {
    size: u64,
    sha512: String,
}

fn open_child(dir: &File, name: &OsStr) -> io::Result<File> {
    #[repr(C)]
    struct How {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    // Linux openat2: BENEATH | NO_SYMLINKS | NO_MAGICLINKS | NO_XDEV.
    // Refuse if unavailable rather than reading through an unverified path.
    let how = How {
        flags: (libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK) as u64,
        mode: 0,
        resolve: 0x08 | 0x04 | 0x02 | 0x01,
    };
    let name = CString::new(name.as_bytes())?;
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            dir.as_raw_fd(),
            name.as_ptr(),
            &how,
            size_of::<How>(),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd as i32) })
}

pub(super) fn fd_path(dir: &File) -> PathBuf {
    PathBuf::from("/proc/self/fd").join(dir.as_raw_fd().to_string())
}

pub(super) fn open_dir(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
}

pub(super) fn named_dir(dir: &File, name: &str) -> io::Result<File> {
    let path = child(&fd_path(dir), name)?;
    let handle = open_child(dir, path.file_name().ok_or_else(invalid)?)?;
    if !handle.metadata()?.is_dir() {
        return Err(invalid());
    }
    Ok(handle)
}

fn invalid() -> io::Error {
    io::Error::other("Unsafe, oversized, changed, or invalid file snapshot.")
}

pub(super) fn confirm_vfat(dir: &File) -> io::Result<()> {
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(dir.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { stat.assume_init() }.f_type != 0x4d44 {
        return Err(io::Error::other(
            "Clover source is not an open VFAT filesystem.",
        ));
    }
    Ok(())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
}

#[derive(Default)]
struct Walk {
    decky_owner: Option<u32>,
    entries: Vec<Entry>,
    bytes: u64,
}

impl Walk {
    fn scan(
        &mut self,
        source: &File,
        target: Option<&Path>,
        prefix: &str,
        depth: usize,
    ) -> io::Result<()> {
        if depth > MAX_DEPTH {
            return Err(invalid());
        }
        let mut folded = BTreeSet::new();
        let mut names = Vec::new();
        for item in fs::read_dir(fd_path(source))? {
            let item = item?;
            let name = item.file_name().into_string().map_err(|_| invalid())?;
            if self.decky_owner.is_some()
                && depth == 0
                && !matches!(name.as_str(), "settings" | "data")
            {
                continue;
            }
            if names.len() + self.entries.len() >= MAX_ENTRIES
                || !valid_name(&name)
                || !folded.insert(name.to_uppercase())
            {
                return Err(invalid());
            }
            // Never open entries already known to be links, devices, sockets or FIFOs.
            let kind = item.file_type()?;
            if !kind.is_file() && !kind.is_dir() {
                return Err(invalid());
            }
            names.push(name);
        }
        names.sort_unstable();
        for name in names {
            if self.entries.len() >= MAX_ENTRIES {
                return Err(invalid());
            }
            let mut opened = open_child(source, OsStr::new(&name))?;
            let meta = opened.metadata()?;
            if let Some(uid) = self.decky_owner {
                if meta.uid() != uid
                    || meta.mode() & 0o022 != 0
                    || (meta.is_file() && meta.nlink() != 1)
                    || (depth == 0 && !meta.is_dir())
                {
                    return Err(io::Error::other(
                        "Decky state must be owned by the current user and contain no writable-by-others, linked, or special entries.",
                    ));
                }
            }
            let relative = format!("{prefix}{name}");
            let output = target.map(|t| t.join(&name));
            if meta.is_dir() {
                self.entries.push(Entry {
                    path: relative.clone(),
                    file: None,
                });
                if let Some(out) = &output {
                    fs::DirBuilder::new().mode(0o700).create(out)?;
                }
                self.scan(
                    &opened,
                    output.as_deref(),
                    &format!("{relative}/"),
                    depth + 1,
                )?;
                if let Some(out) = &output {
                    open_dir(out)?.sync_all()?;
                }
            } else if meta.is_file() {
                let cap = MAX_FILE.min(MAX_BYTES - self.bytes);
                if meta.len() > cap {
                    return Err(invalid());
                }
                let mut out = output
                    .as_ref()
                    .map(|p| {
                        OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .mode(0o600)
                            .open(p)
                    })
                    .transpose()?;
                let mut hash = Sha512::new();
                let mut size = 0_u64;
                let mut buf = [0_u8; 32 * 1024];
                loop {
                    let count = opened.read(&mut buf)?;
                    if count == 0 {
                        break;
                    }
                    size += count as u64;
                    if size > cap {
                        return Err(invalid());
                    }
                    hash.update(&buf[..count]);
                    if let Some(out) = &mut out {
                        out.write_all(&buf[..count])?;
                    }
                }
                let after = opened.metadata()?;
                if size != meta.len()
                    || size != after.len()
                    || (
                        meta.mtime(),
                        meta.mtime_nsec(),
                        meta.ctime(),
                        meta.ctime_nsec(),
                    ) != (
                        after.mtime(),
                        after.mtime_nsec(),
                        after.ctime(),
                        after.ctime_nsec(),
                    )
                {
                    return Err(invalid());
                }
                if let Some(out) = &out {
                    out.sync_all()?;
                }
                self.bytes += size;
                self.entries.push(Entry {
                    path: relative,
                    file: Some(FileInfo {
                        size,
                        sha512: format!("{:x}", hash.finalize()),
                    }),
                });
            } else {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

fn walk(source: &File, output: Option<&Path>, scope: Scope) -> io::Result<Vec<Entry>> {
    let mut walk = Walk {
        decky_owner: if let Scope::Decky { uid } = scope {
            Some(uid)
        } else {
            None
        },
        ..Default::default()
    };
    if walk.decky_owner.is_some_and(|uid| {
        source
            .metadata()
            .map(|m| m.uid() != uid || m.mode() & 0o022 != 0)
            .unwrap_or(true)
    }) {
        return Err(invalid());
    }
    walk.scan(source, output, "", 0)?;
    match scope {
        Scope::Decky { .. } if walk.entries.is_empty() => {
            return Err(io::Error::other(
                "No standard Decky settings or runtime data directory found.",
            ));
        }
        Scope::Decky { .. } => {}
        Scope::Clover => {
            for (name, limit) in KEY_FILES {
                if !walk.entries.iter().any(|e| {
                    e.path.eq_ignore_ascii_case(name)
                        && e.file
                            .as_ref()
                            .is_some_and(|f| f.size > 0 && f.size <= limit)
                }) {
                    return Err(invalid());
                }
            }
        }
        Scope::Esp => {
            let efi = walk
                .entries
                .iter()
                .any(|e| e.file.is_none() && e.path.eq_ignore_ascii_case("EFI"));
            let has_loader = walk.entries.iter().any(|e| {
                e.path.split_once('/').is_some_and(|(first, rest)| {
                    first.eq_ignore_ascii_case("EFI")
                        && rest.len() > 4
                        && rest.as_bytes()[rest.len() - 4..].eq_ignore_ascii_case(b".efi")
                }) && e.file.as_ref().is_some_and(|f| f.size > 0)
            });
            if !efi || !has_loader {
                return Err(io::Error::other(
                    "No populated EFI loader directory was found on the VFAT volume.",
                ));
            }
        }
    }
    Ok(walk.entries)
}

fn make_folder(root: &Path, prefix: &str, scope: Scope) -> io::Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new()
        .prefix(&format!(".{prefix}"))
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in(root)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(dir.path().join(scope.payload()))?;
    Ok(dir)
}

pub(super) fn backup(mount: &Path, home: &Path, uid: u32) -> io::Result<PathBuf> {
    let mount = open_dir(mount)?;
    confirm_vfat(&mount)?;
    let clover = named_dir(&named_dir(&mount, "EFI")?, "CLOVER")?;
    backup_pinned(&clover, home, uid)
}

pub(super) fn publish(stage: tempfile::TempDir, root: &Path) -> io::Result<PathBuf> {
    let name = stage
        .path()
        .file_name()
        .and_then(OsStr::to_str)
        .and_then(|n| n.strip_prefix('.'))
        .ok_or_else(invalid)?;
    let dest = root.join(name);
    let parent = open_dir(root)?;
    crate::safe_fs::rename_new(stage.path(), &dest)?;
    parent.sync_all()?;
    Ok(dest)
}

fn backup_pinned(clover: &File, home: &Path, uid: u32) -> io::Result<PathBuf> {
    save(clover, home, uid, Scope::Clover, "clover-")
}

fn mount_matches(text: &str, id: u64, mount: &Path) -> bool {
    text.lines().any(|line| {
        let Some((left, right)) = line.split_once(" - ") else {
            return false;
        };
        let mut fields = left.split_ascii_whitespace();
        fields.next().and_then(|x| x.parse::<u64>().ok()) == Some(id)
            && fields.nth(2) == Some("/")
            && fields.next().is_some_and(|p| Path::new(p) == mount)
            && right.split_ascii_whitespace().next() == Some("vfat")
    })
}

pub(super) fn esp_root(mount: &Path) -> io::Result<File> {
    let root = open_dir(mount)?;
    confirm_vfat(&root)?;
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", root.as_raw_fd()))?;
    let id = info
        .lines()
        .find_map(|l| l.strip_prefix("mnt_id:")?.trim().parse().ok())
        .ok_or_else(invalid)?;
    if !mount_matches(&fs::read_to_string(super::MOUNTINFO)?, id, mount) {
        return Err(io::Error::other(
            "Expected the exact root of a mounted VFAT volume, not a subdirectory or switched mount.",
        ));
    }
    Ok(root)
}

pub(super) fn esp_backup(mount: &Path, home: &Path, uid: u32) -> io::Result<PathBuf> {
    let source = esp_root(mount)?;
    if source.metadata()?.dev() == fs::metadata(home)?.dev() {
        return Err(io::Error::other(
            "ESP backups must be saved outside the source volume.",
        ));
    }
    let root = drafts(home, uid)?;
    if source.metadata()?.dev() == fs::metadata(&root)?.dev() {
        return Err(io::Error::other(
            "ESP backups must be saved outside the source volume.",
        ));
    }
    save_at(&source, &root, Scope::Esp, "esp-files-")
}

fn save(source: &File, home: &Path, uid: u32, scope: Scope, prefix: &str) -> io::Result<PathBuf> {
    save_at(source, &drafts(home, uid)?, scope, prefix)
}

pub(super) fn save_vendor_candidate(source: &File, root: &Path) -> io::Result<PathBuf> {
    save_at(
        source,
        root,
        Scope::Clover,
        super::vendor_tree::CANDIDATE_PREFIX,
    )
}

fn save_at(source: &File, root: &Path, scope: Scope, prefix: &str) -> io::Result<PathBuf> {
    let stage = make_folder(root, prefix, scope)?;
    let payload = stage.path().join(scope.payload());
    let entries = walk(source, Some(&payload), scope)?;
    let handle = open_dir(&payload)?;
    if walk(source, None, scope)? != entries || walk(&handle, None, scope)? != entries {
        return Err(invalid());
    }
    file(
        stage.path(),
        scope.manifest(),
        &serde_json::to_vec(&entries).map_err(io::Error::other)?,
    )?;
    handle.sync_all()?;
    open_dir(stage.path())?.sync_all()?;
    publish(stage, root)
}

pub(super) fn bounded(dir: &File, name: &OsStr, cap: u64) -> io::Result<Vec<u8>> {
    let handle = open_child(dir, name)?;
    let metadata = handle.metadata()?;
    if !metadata.is_file() || metadata.len() > cap {
        return Err(invalid());
    }
    let mut data = Vec::new();
    handle.take(cap + 1).read_to_end(&mut data)?;
    if data.len() as u64 != metadata.len() {
        return Err(invalid());
    }
    Ok(data)
}

fn expected(dir: &File, scope: Scope) -> io::Result<Vec<Entry>> {
    let data = bounded(dir, OsStr::new(scope.manifest()), MANIFEST_LIMIT)?;
    let expected: Vec<Entry> = serde_json::from_slice(&data).map_err(io::Error::other)?;
    if expected.len() > MAX_ENTRIES {
        return Err(invalid());
    }
    Ok(expected)
}

pub(super) fn rehearse(folder: &Path, home: &Path, uid: u32) -> io::Result<PathBuf> {
    copy_verified(folder, home, uid, Scope::Clover, "clover-rehearsal-")
}

pub(super) fn decky_backup(home: &Path, uid: u32) -> io::Result<PathBuf> {
    private(home, uid, 0o022)?;
    let pinned = open_dir(home)?;
    let source = open_child(&pinned, OsStr::new("homebrew"))?;
    if !source.metadata()?.is_dir() {
        return Err(invalid());
    }
    save(&source, home, uid, Scope::Decky { uid }, "decky-state-")
}

pub(super) fn decky_rehearse(id: &str, home: &Path, uid: u32) -> io::Result<PathBuf> {
    let backup = drafts(home, uid)?.join(id);
    copy_verified(
        &backup,
        home,
        uid,
        Scope::Decky { uid },
        "decky-state-rehearsal-",
    )
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct DeckyRestore {
    device: u64,
    inode: u64,
}

pub(super) fn decky_restore(
    id: &str,
    group: &str,
    home: &Path,
    uid: u32,
    op: DeckyMove,
    ready: impl Fn() -> io::Result<()>,
) -> io::Result<PathBuf> {
    if !matches!(group, "settings" | "data") {
        return Err(io::Error::other("Choose only settings or data."));
    }
    ready()?;
    let home_dir = open_dir(home)?;
    let homebrew = open_child(&home_dir, OsStr::new("homebrew"))?;
    let owner = homebrew.metadata()?;
    if !owner.is_dir() || owner.uid() != uid || owner.mode() & 0o022 != 0 {
        return Err(invalid());
    }
    if unsafe { libc::flock(homebrew.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other("Another Decky state operation is active."));
    }
    let root = drafts(home, uid)?;
    let path = root.join(id);
    private(&path, uid, 0o077)?;
    let note = open_dir(&path)?;
    let note_path = fd_path(&note);
    let scope = Scope::Decky { uid };
    let original = open_child(&note, OsStr::new(scope.payload()))?;
    let all = expected(&note, scope)?;
    if walk(&original, None, scope)? != all {
        return Err(invalid());
    }
    let selected = all
        .into_iter()
        .filter(|e| {
            e.path == group
                || e.path
                    .strip_prefix(group)
                    .is_some_and(|s| s.starts_with('/'))
        })
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return Err(io::Error::other(
            "The selected backup has no such data directory.",
        ));
    }
    let marker = format!("restore-{group}-v1.json");
    let target = fd_path(&homebrew).join(group);
    // Validate only the selected subtree, using the same policy as backup.
    let scan = |dir: &File, output: Option<&Path>| -> io::Result<Vec<Entry>> {
        let mut walk = Walk {
            decky_owner: Some(uid),
            entries: vec![Entry {
                path: group.into(),
                file: None,
            }],
            bytes: 0,
        };
        let meta = dir.metadata()?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o022 != 0 {
            return Err(invalid());
        }
        walk.scan(dir, output, &format!("{group}/"), 1)?;
        Ok(walk.entries)
    };
    let check_mount = || -> io::Result<()> {
        ready()?;
        let found = open_child(&home_dir, OsStr::new("homebrew"))?.metadata()?;
        if (found.dev(), found.ino()) != (owner.dev(), owner.ino()) {
            return Err(invalid());
        }
        Ok(())
    };
    let parked = format!("parked-{group}");
    if op != DeckyMove::Restore {
        let (parent, leaf, source, dest, result) = if op == DeckyMove::Park {
            (
                &homebrew,
                group,
                target,
                note_path.join(&parked),
                path.join(&parked),
            )
        } else {
            (
                &note,
                parked.as_str(),
                note_path.join(&parked),
                target,
                home.join("homebrew").join(group),
            )
        };
        let record: DeckyRestore = serde_json::from_slice(&bounded(&note, marker.as_ref(), 512)?)
            .map_err(io::Error::other)?;
        let live = open_child(parent, leaf.as_ref())?;
        let meta = live.metadata()?;
        if record
            != (DeckyRestore {
                device: meta.dev(),
                inode: meta.ino(),
            })
            || scan(&live, None)? != selected
        {
            return Err(io::Error::other(
                "Restored data changed; nothing was moved.",
            ));
        }
        check_mount()?;
        let confirmed = open_child(parent, leaf.as_ref())?.metadata()?;
        if (confirmed.dev(), confirmed.ino()) != (meta.dev(), meta.ino())
            || scan(&live, None)? != selected
        {
            return Err(invalid());
        }
        crate::safe_fs::rename_new(&source, &dest)?;
        note.sync_all()?;
        homebrew.sync_all()?;
        let moved = fs::symlink_metadata(&dest)?;
        if !moved.is_dir() || (moved.dev(), moved.ino()) != (meta.dev(), meta.ino()) {
            return Err(io::Error::other(
                "Decky data moved, but the destination changed. Check both locations.",
            ));
        }
        return Ok(result);
    }
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
        Ok(_) => {
            return Err(io::Error::other(
                "That Decky directory already exists; it was not replaced.",
            ));
        }
    }
    // A retry must not adopt an unrelated directory or replace an earlier receipt.
    for entry in [&parked, &marker] {
        match fs::symlink_metadata(note_path.join(entry)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
            Ok(_) => {
                return Err(io::Error::other(
                    "A previous Decky restore exists. Check the parked data before reapplying.",
                ));
            }
        }
    }
    let staged = tempfile::Builder::new()
        .prefix(".decky-restore-")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in(&note_path)?;
    let src = open_child(&original, group.as_ref())?;
    let out = open_dir(staged.path())?;
    if scan(&src, Some(staged.path()))? != selected
        || scan(&out, None)? != selected
        || scan(&src, None)? != selected
    {
        return Err(invalid());
    }
    out.sync_all()?;
    let meta = out.metadata()?;
    let record = DeckyRestore {
        device: meta.dev(),
        inode: meta.ino(),
    };
    check_mount()?;
    file(
        &note_path,
        &marker,
        &serde_json::to_vec(&record).map_err(io::Error::other)?,
    )?;
    // A racing destination after validation must leave a complete recovery
    // copy that --decky-state-reapply can verify, not an orphaned receipt.
    let retained = note_path.join(&parked);
    crate::safe_fs::rename_new(staged.path(), &retained)?;
    note.sync_all()?;
    check_mount()?;
    let retained_dir = open_child(&note, parked.as_ref())?;
    let m = retained_dir.metadata()?;
    if (m.dev(), m.ino()) != (meta.dev(), meta.ino()) || scan(&retained_dir, None)? != selected {
        return Err(invalid());
    }
    crate::safe_fs::rename_new(&retained, &target).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("Restore not published. Verified data retained for --decky-state-reapply. {e}"),
        )
    })?;
    homebrew.sync_all()?;
    note.sync_all()?;
    Ok(home.join("homebrew").join(group))
}

pub(super) fn esp_rehearse(folder: &Path, home: &Path, uid: u32) -> io::Result<PathBuf> {
    copy_verified(folder, home, uid, Scope::Esp, "esp-rehearsal-")
}

pub(super) fn esp_verify(mount: &Path, folder: &Path, uid: u32) -> io::Result<PathBuf> {
    private(folder, uid, 0o077)?;
    let target = esp_root(mount)?;
    let handle = open_dir(folder)?;
    let expected = expected(&handle, Scope::Esp)?;
    let payload = named_dir(&handle, ESP_PAYLOAD)?;
    verify_esp(&target, &payload, &expected)?;
    Ok(mount.to_path_buf())
}

/// Digest the exact canonical ESP snapshot, optionally projecting one pinned
/// loader replacement. Never applies the projection to the mounted filesystem.
pub(super) fn esp_digest(esp: &File, replacement: Option<(&[u8], &[u8])>) -> io::Result<String> {
    let mut entries = walk(esp, None, Scope::Esp)?;
    if let Some((old, new)) = replacement {
        let old_hash = format!("{:x}", Sha512::digest(old));
        let entry = entries
            .iter_mut()
            .find(|entry| entry.path.eq_ignore_ascii_case("EFI/CLOVER/CLOVERX64.efi"))
            .and_then(|entry| entry.file.as_mut())
            .ok_or_else(invalid)?;
        if entry.size != old.len() as u64 || entry.sha512 != old_hash {
            return Err(invalid());
        }
        *entry = FileInfo {
            size: new.len() as u64,
            sha512: format!("{:x}", Sha512::digest(new)),
        };
    }
    let bytes = serde_json::to_vec(&entries).map_err(io::Error::other)?;
    Ok(format!("{:x}", Sha512::digest(&bytes)))
}

/// Bind all paths other than these specific transaction directories.
pub(super) fn esp_outside_digest(esp: &File, excluded: &[&str]) -> io::Result<String> {
    let mut entries = walk(esp, None, Scope::Esp)?;
    let excluded: Vec<_> = excluded
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    entries.retain(|entry| {
        let p = entry.path.to_ascii_lowercase();
        !excluded.iter().any(|prefix| {
            p == *prefix
                || p.strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    });
    clover_manifest_digest(&entries)
}

fn verify_esp(target: &File, payload: &File, expected: &[Entry]) -> io::Result<()> {
    if walk(payload, None, Scope::Esp)? != expected || walk(target, None, Scope::Esp)? != expected {
        return Err(io::Error::other(
            "ESP file tree or SHA-512 manifest mismatch; nothing was written.",
        ));
    }
    Ok(())
}

fn copy_verified(
    folder: &Path,
    home: &Path,
    uid: u32,
    scope: Scope,
    prefix: &str,
) -> io::Result<PathBuf> {
    private(folder, uid, 0o077)?;
    let handle = open_dir(folder)?;
    let expected = expected(&handle, scope)?;
    let root = drafts(home, uid)?;
    let original = named_dir(&handle, scope.payload())?;
    let stage = make_folder(&root, prefix, scope)?;
    let payload = stage.path().join(scope.payload());
    if walk(&original, Some(&payload), scope)? != expected
        || walk(&open_dir(&payload)?, None, scope)? != expected
        || walk(&original, None, scope)? != expected
    {
        return Err(invalid());
    }
    open_dir(&payload)?.sync_all()?;
    open_dir(stage.path())?.sync_all()?;
    publish(stage, &root)
}

/// Copy a bounded local Clover snapshot into an existing empty staging directory.
pub(super) fn stage_clover(folder: &Path, staging: &Path, uid: u32) -> io::Result<String> {
    stage_pinned_clover(folder, staging, uid, None)
}

pub(super) fn stage_pinned_clover(
    folder: &Path,
    staging: &Path,
    uid: u32,
    pinned: Option<&str>,
) -> io::Result<String> {
    private(folder, uid, 0o077)?;
    let backup = open_dir(folder)?;
    let manifest = expected(&backup, Scope::Clover)?;
    let digest = clover_manifest_digest(&manifest)?;
    let source = named_dir(&backup, PAYLOAD)?;
    if let Some(pinned) = pinned
        && (pinned != super::vendor_tree::CANDIDATE_DIGEST || vendor_digest(&source)? != pinned)
    {
        return Err(io::Error::other(
            "The official Clover candidate tree was changed.",
        ));
    }
    // Never copy from a manifest whose payload disagrees with it.
    if walk(&source, None, Scope::Clover)? != manifest {
        return Err(invalid());
    }
    let target = open_dir(staging)?;
    let pinned = fd_path(&target);
    if fs::read_dir(&pinned)?.next().is_some()
        || walk(&source, Some(&pinned), Scope::Clover)? != manifest
        || walk(&target, None, Scope::Clover)? != manifest
        || walk(&source, None, Scope::Clover)? != manifest
    {
        return Err(invalid());
    }
    target.sync_all()?;
    Ok(digest)
}

// Reconstruct the original official digest by substituting only the known
// menu template after independently checking every byte of the derived config.
pub(super) fn vendor_digest(dir: &File) -> io::Result<String> {
    let mut entries = walk(dir, None, Scope::Clover)?;
    let xml = bounded(dir, OsStr::new("config.plist"), 8192)?;
    if xml != super::release::VM_CONFIG {
        super::vendor_preferences::verify(&xml, |path| {
            entries
                .iter()
                .any(|entry| entry.path == path && entry.file.is_some())
        })?;
    }
    let config = entries
        .iter_mut()
        .find(|e| e.path == "config.plist")
        .and_then(|e| e.file.as_mut())
        .ok_or_else(invalid)?;
    if config.size != xml.len() as u64 || config.sha512 != format!("{:x}", Sha512::digest(&xml)) {
        return Err(invalid());
    }
    let original = super::release::VM_CONFIG;
    *config = FileInfo {
        size: original.len() as u64,
        sha512: format!("{:x}", Sha512::digest(original)),
    };
    clover_manifest_digest(&entries)
}

pub(super) fn clover_digest(dir: &File) -> io::Result<String> {
    clover_manifest_digest(&walk(dir, None, Scope::Clover)?)
}

fn clover_manifest_digest(manifest: &[Entry]) -> io::Result<String> {
    let bytes = serde_json::to_vec(manifest).map_err(io::Error::other)?;
    Ok(format!("{:x}", Sha512::digest(&bytes)))
}

pub(super) fn config(folder: &Path) -> io::Result<Vec<u8>> {
    let handle = open_dir(folder)?;
    let expected = expected(&handle, Scope::Clover)?;
    let original = named_dir(&handle, PAYLOAD)?;
    let path = child(&fd_path(&original), KEY_FILES[1].0)?;
    let config = bounded(
        &original,
        path.file_name().ok_or_else(invalid)?,
        KEY_FILES[1].1,
    )?;
    let digest = format!("{:x}", Sha512::digest(&config));
    if walk(&original, None, Scope::Clover)? != expected
        || !expected.iter().any(|e| {
            e.path.eq_ignore_ascii_case(KEY_FILES[1].0)
                && e.file.as_ref().is_some_and(|f| f.sha512 == digest)
        })
    {
        return Err(invalid());
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("CLOVERX64.efi"), b"loader fixture").unwrap();
        fs::write(root.path().join("Config.plist"), b"<plist><dict/></plist>").unwrap();
        fs::create_dir_all(root.path().join("themes/Empty")).unwrap();
        fs::create_dir_all(root.path().join("drivers/UEFI")).unwrap();
        fs::write(root.path().join("drivers/UEFI/Example.efi"), b"abc").unwrap();
        root
    }

    #[test]
    fn recovery_digest_excludes_only_named_subtrees() {
        let fixture = tempfile::tempdir().unwrap();
        let esp = open_dir(fixture.path()).unwrap();
        let path = fixture.path().join("EFI");
        for name in ["CLOVER", "SteamOS", "CLOVER-other"] {
            fs::create_dir_all(path.join(name)).unwrap();
            fs::write(path.join(name).join("Boot.efi"), name.as_bytes()).unwrap();
        }
        let before = esp_outside_digest(&esp, &["EFI/CLOVER"]).unwrap();
        fs::rename(
            path.join("CLOVER"),
            path.join(".clover-tree-example-previous"),
        )
        .unwrap();
        fs::create_dir(path.join("CLOVER")).unwrap();
        fs::write(path.join("CLOVER/config.plist"), b"changed active").unwrap();
        let excluded = ["EFI/CLOVER", "EFI/.clover-tree-example-previous"];
        assert_eq!(esp_outside_digest(&esp, &excluded).unwrap(), before);
        fs::write(path.join("CLOVER-other/Boot.efi"), b"changed unrelated").unwrap();
        assert_ne!(esp_outside_digest(&esp, &excluded).unwrap(), before);
    }

    #[test]
    fn staged_clover_restore_matches_manifest_and_refuses_bad_input() {
        let original = fixture();
        let home = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let backup = backup_pinned(&open_dir(original.path()).unwrap(), home.path(), uid).unwrap();
        let staging = tempfile::tempdir().unwrap();
        let digest = stage_clover(&backup, staging.path(), uid).unwrap();
        assert_eq!(digest.len(), 128);
        assert_eq!(
            fs::read(staging.path().join("drivers/UEFI/Example.efi")).unwrap(),
            b"abc"
        );
        assert!(staging.path().join("themes/Empty").is_dir());
        assert!(stage_clover(&backup, staging.path(), uid).is_err());
        let fresh = tempfile::tempdir().unwrap();
        fs::write(backup.join("CLOVER/drivers/UEFI/Example.efi"), b"xyz").unwrap();
        assert!(stage_clover(&backup, fresh.path(), uid).is_err());
        assert_eq!(fs::read_dir(fresh.path()).unwrap().count(), 0);
    }

    #[test]
    fn late_decky_destination_conflict_retains_the_verified_directory_for_reapply() {
        let home = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let live = home.path().join("homebrew/data");
        fs::create_dir_all(&live).unwrap();
        fs::write(live.join("file"), b"saved").unwrap();
        let backup = decky_backup(home.path(), uid).unwrap();
        let id = backup.file_name().unwrap().to_str().unwrap();
        fs::rename(&live, home.path().join("original")).unwrap();
        let collision = || {
            if backup.join("parked-data").exists() && !live.exists() {
                fs::write(&live, b"concurrent")?;
            }
            Ok(())
        };
        assert!(
            decky_restore(id, "data", home.path(), uid, DeckyMove::Restore, collision).is_err()
        );
        assert_eq!(fs::read(&live).unwrap(), b"concurrent");
        assert_eq!(fs::read(backup.join("parked-data/file")).unwrap(), b"saved");
        fs::remove_file(&live).unwrap();
        decky_restore(id, "data", home.path(), uid, DeckyMove::Reapply, || Ok(())).unwrap();
        assert_eq!(fs::read(live.join("file")).unwrap(), b"saved");
    }

    #[test]
    fn decky_restore_never_overwrites_and_parks_only_unchanged_own_restore() {
        let home = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let live = home.path().join("homebrew/settings");
        fs::create_dir_all(&live).unwrap();
        fs::write(live.join("fixture.json"), b"before").unwrap();
        let backup = decky_backup(home.path(), uid).unwrap();
        let id = backup.file_name().unwrap().to_str().unwrap();
        let verify = || Ok(());
        let run = |park| {
            decky_restore(
                id,
                "settings",
                home.path(),
                uid,
                if park {
                    DeckyMove::Park
                } else {
                    DeckyMove::Restore
                },
                verify,
            )
        };
        assert!(run(false).is_err());
        assert!(run(true).is_err());
        fs::rename(&live, home.path().join("outside-fixture")).unwrap();
        assert!(
            decky_restore(
                id,
                "settings",
                home.path(),
                uid,
                DeckyMove::Restore,
                || Err(io::Error::other("running"))
            )
            .is_err()
        );
        assert!(!live.exists());
        assert_eq!(run(false).unwrap(), live);
        fs::write(live.join("fixture.json"), b"changed").unwrap();
        assert!(run(true).is_err());
        assert_eq!(fs::read(live.join("fixture.json")).unwrap(), b"changed");
        fs::write(live.join("fixture.json"), b"before").unwrap();
        let parked = run(true).unwrap();
        assert!(!live.exists());
        assert_eq!(fs::read(parked.join("fixture.json")).unwrap(), b"before");
        assert!(run(false).is_err());
        let redo = || decky_restore(id, "settings", home.path(), uid, DeckyMove::Reapply, verify);
        let inode = fs::metadata(&parked).unwrap().ino();
        fs::write(parked.join("fixture.json"), b"changed").unwrap();
        assert!(redo().is_err());
        fs::write(parked.join("fixture.json"), b"before").unwrap();
        fs::create_dir(&live).unwrap();
        assert!(redo().is_err());
        fs::remove_dir(&live).unwrap();
        assert_eq!(redo().unwrap(), live);
        assert_eq!(fs::metadata(&live).unwrap().ino(), inode);
        assert!(redo().is_err());
        assert_eq!(run(true).unwrap(), parked);
    }

    #[test]
    fn projected_esp_digest_matches_only_the_exact_new_tree() {
        let root = tempfile::tempdir().unwrap();
        let clover = root.path().join("EFI/CLOVER");
        fs::create_dir_all(&clover).unwrap();
        let path = clover.join("CLOVERX64.efi");
        fs::write(&path, b"old release").unwrap();
        fs::write(clover.join("config.plist"), b"configuration").unwrap();
        let esp = open_dir(root.path()).unwrap();
        let projected = esp_digest(&esp, Some((b"old release", b"new release"))).unwrap();
        assert_ne!(projected, esp_digest(&esp, None).unwrap());
        assert!(esp_digest(&esp, Some((b"wrong old", b"new release"))).is_err());
        fs::write(path, b"new release").unwrap();
        assert_eq!(projected, esp_digest(&esp, None).unwrap());
        fs::write(clover.join("config.plist"), b"changed").unwrap();
        assert_ne!(projected, esp_digest(&esp, None).unwrap());
    }

    #[test]
    fn snapshot_checks_every_file_and_rehearses_empty_and_nested_directories() {
        let source = fixture();
        let home = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        assert!(backup(source.path(), home.path(), uid).is_err()); // not an ESP
        let pinned = open_dir(source.path()).unwrap();
        let backup = backup_pinned(&pinned, home.path(), uid).unwrap();
        let recovered = rehearse(&backup, home.path(), uid).unwrap();
        assert_eq!(
            fs::read(recovered.join("CLOVER/drivers/UEFI/Example.efi")).unwrap(),
            b"abc"
        );
        assert!(recovered.join("CLOVER/themes/Empty").is_dir());
        assert_eq!(config(&backup).unwrap(), b"<plist><dict/></plist>");
        let payload = backup.join(PAYLOAD);
        fs::write(payload.join("drivers/UEFI/Example.efi"), b"bad").unwrap();
        assert!(rehearse(&backup, home.path(), uid).is_err());
        assert!(config(&backup).is_err());
        fs::write(payload.join("drivers/UEFI/Example.efi"), b"abc").unwrap();
        fs::write(payload.join("added.efi"), b"unlisted").unwrap();
        assert!(rehearse(&backup, home.path(), uid).is_err());
        assert_eq!(
            fs::read(source.path().join("drivers/UEFI/Example.efi")).unwrap(),
            b"abc"
        );
        assert_eq!(
            fs::read_dir(drafts(home.path(), uid).unwrap())
                .unwrap()
                .count(),
            2
        );
    }

    #[test]
    fn snapshot_rejects_aliases_links_and_limits_without_leaving_partial_output() {
        let source = fixture();
        let home = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let pinned = open_dir(source.path()).unwrap();
        let bad = source.path().join("themes/bad");
        symlink("/etc", &bad).unwrap();
        assert!(backup_pinned(&pinned, home.path(), uid).is_err());
        fs::remove_file(&bad).unwrap();
        fs::write(source.path().join("config.plist"), b"alias").unwrap();
        assert!(backup_pinned(&pinned, home.path(), uid).is_err());
        fs::remove_file(source.path().join("config.plist")).unwrap();
        File::create(&bad).unwrap().set_len(MAX_FILE + 1).unwrap();
        assert!(backup_pinned(&pinned, home.path(), uid).is_err());
        assert_eq!(
            fs::read_dir(drafts(home.path(), uid).unwrap())
                .unwrap()
                .count(),
            0
        );
    }
    #[test]
    fn full_esp_rehearses_all_vendors_and_refuses_modified_or_extra_entries() {
        let source = tempfile::tempdir().unwrap();
        for dir in [
            "EFI/BOOT",
            "EFI/SteamOS",
            "EFI/Microsoft/Boot",
            "other/empty",
        ] {
            fs::create_dir_all(source.path().join(dir)).unwrap();
        }
        for name in [
            "EFI/BOOT/BOOTX64.EFI",
            "EFI/SteamOS/steam.efi",
            "EFI/Microsoft/Boot/bootmgfw.efi",
            "readme.txt",
        ] {
            fs::write(source.path().join(name), name).unwrap();
        }
        let home = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let pinned = open_dir(source.path()).unwrap();
        let backup = save(&pinned, home.path(), uid, Scope::Esp, "esp-files-").unwrap();
        assert!(backup.join(ESP_MANIFEST).is_file());
        assert!(rehearse(&backup, home.path(), uid).is_err());
        let result = esp_rehearse(&backup, home.path(), uid)
            .unwrap()
            .join(ESP_PAYLOAD);
        let target = open_dir(&result).unwrap();
        let manifest = expected(&open_dir(&backup).unwrap(), Scope::Esp).unwrap();
        let payload = open_dir(&backup.join(ESP_PAYLOAD)).unwrap();
        assert!(result.join("other/empty").is_dir());
        assert!(verify_esp(&target, &payload, &manifest).is_ok());
        fs::write(result.join("extra.efi"), b"not in backup").unwrap();
        assert!(verify_esp(&target, &payload, &manifest).is_err());
        fs::write(backup.join("ESP/EFI/SteamOS/steam.efi"), b"tampered").unwrap();
        assert!(esp_rehearse(&backup, home.path(), uid).is_err());
    }

    #[test]
    fn only_the_pinned_exact_vfat_root_matches_for_an_esp() {
        let fixture =
            "12 2 7:0 / /esp ro - vfat /dev/loop3 ro\n13 2 7:0 /EFI /efi rw - vfat /dev/loop3 rw\n";
        assert!(mount_matches(fixture, 12, Path::new("/esp")));
        assert!(!mount_matches(fixture, 13, Path::new("/efi")));
        assert!(!mount_matches(fixture, 13, Path::new("/esp")));
    }
}
