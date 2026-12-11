//! Prepare and register one managed ext4 or dedicated Btrfs swap file. Never starts or stops swap.
use crate::{safe_fs, swap_btrfs_subvolume};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

mod mount_unit;

const DATA: &str = "var/lib/steamos_toolbox";
const SYS: &str = "etc/systemd/system";
const UNIT: &str = "var-lib-steamos_toolbox-ready-swapfile.swap";
const LINK_TARGET: &str = "../var-lib-steamos_toolbox-ready-swapfile.swap";
const LABEL: &str = "STOS_TOOLBOX";
const GIB: u64 = 1024 * 1024 * 1024;
const SIZES: [u64; 3] = [GIB, 2 * GIB, 16 * GIB];
const UNIT_TEXT: &str = "# Managed by SteamOS Toolbox\n[Unit]\nDescription=SteamOS Toolbox disk swap\nConditionPathExists=/var/lib/steamos_toolbox/ready/swapfile\n\n[Swap]\nWhat=/var/lib/steamos_toolbox/ready/swapfile\nPriority=10\n\n[Install]\nWantedBy=swap.target\n";

const BTRFS_UNIT_TEXT: &str = "# Managed by SteamOS Toolbox\n[Unit]\nDescription=SteamOS Toolbox disk swap\nRequiresMountsFor=/var/lib/steamos_toolbox\nConditionPathIsMountPoint=/var/lib/steamos_toolbox\nConditionPathExists=/var/lib/steamos_toolbox/ready/swapfile\n\n[Swap]\nWhat=/var/lib/steamos_toolbox/ready/swapfile\nPriority=10\n\n[Install]\nWantedBy=swap.target\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    Ext4,
    Btrfs,
}

impl Layout {
    fn unit(self) -> &'static str {
        match self {
            Self::Ext4 => UNIT_TEXT,
            Self::Btrfs => BTRFS_UNIT_TEXT,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Prepare(u64),
    PrepareBtrfs(u64),
    PrepareBtrfsSubvolume(u64),
    InitBtrfsSubvolume([u8; 36]),
    RegisterBtrfsMount([u8; 36]),
    RollbackBtrfsMount([u8; 36]),
    Arm,
    Rollback,
}

impl Operation {
    pub fn parse(args: &[String]) -> Result<Self, &'static str> {
        match args {
            [op, n] if op == "prepare" && n == "1g" => Ok(Self::Prepare(GIB)),
            [op, n] if op == "prepare" && n == "2g" => Ok(Self::Prepare(2 * GIB)),
            [op, n] if op == "prepare" && n == "16g" => Ok(Self::Prepare(16 * GIB)),
            [op, n] if matches!(op.as_str(), "prepare-btrfs" | "prepare-btrfs-subvolume") => {
                let size = match n.as_str() {
                    "1g" => GIB,
                    "2g" => 2 * GIB,
                    "16g" => 16 * GIB,
                    _ => return Err("Use exactly 1g, 2g or 16g."),
                };
                Ok(if op == "prepare-btrfs" {
                    Self::PrepareBtrfs(size)
                } else {
                    Self::PrepareBtrfsSubvolume(size)
                })
            }
            [op, uuid]
                if matches!(
                    op.as_str(),
                    "init-btrfs-subvolume" | "register-btrfs-mount" | "rollback-btrfs-mount"
                ) =>
            {
                if !swap_btrfs_subvolume::valid_uuid(uuid) {
                    return Err("Use the exact UUID of the deliberately mounted Btrfs filesystem.");
                }
                let uuid = uuid.to_ascii_lowercase();
                let bytes = uuid
                    .as_bytes()
                    .try_into()
                    .map_err(|_| "Invalid filesystem UUID.")?;
                Ok(match op.as_str() {
                    "init-btrfs-subvolume" => Self::InitBtrfsSubvolume(bytes),
                    "register-btrfs-mount" => Self::RegisterBtrfsMount(bytes),
                    _ => Self::RollbackBtrfsMount(bytes),
                })
            }
            [op] if op == "arm" => Ok(Self::Arm),
            [op] if op == "rollback" => Ok(Self::Rollback),
            _ => Err(
                "Use prepare, prepare-btrfs or prepare-btrfs-subvolume with 1g|2g|16g, init-btrfs-subvolume UUID, register-btrfs-mount UUID, rollback-btrfs-mount UUID, arm, or rollback. No custom paths are accepted.",
            ),
        }
    }
    pub fn describe(self) -> String {
        match self {
            Self::Prepare(n) => format!("Prepare a private, fully allocated {} GiB swap file in /{DATA}/ready, only on writable ext4 with sufficient reserved free space. No swap is activated and no system unit is registered.", n / GIB),
            Self::PrepareBtrfs(n) => format!("Prepare a {} GiB swap file only on an empty, dedicated, single-device Btrfs volume mounted at /{DATA}. Requires btrfs-progs 6.1 or later and leaves existing mounts, profiles, and active swap unchanged.", n / GIB),
            Self::PrepareBtrfsSubvolume(n) => format!("Prepare {} GiB in the pre-mounted empty /@steamos-toolbox-swap subvolume at /{DATA}. Requires a matching persistent fstab entry or exact Toolbox mount unit. No mounts, swap activation, or fstab changes.", n / GIB),
            Self::InitBtrfsSubvolume(uuid) => format!("Create an isolated empty swap subvolume on UUID {} only at the fixed top-level mount {}; output a mount entry for administrator review. Does not mount, edit fstab, create a swap file or enable swap.", String::from_utf8_lossy(&uuid), swap_btrfs_subvolume::TOP),
            Self::RegisterBtrfsMount(uuid) => format!("Stage an exact mount unit for the currently mounted, verified private Btrfs swap subvolume on UUID {}. It will be pulled in by the next-boot swap registration only; no fstab edit, mount, daemon reload or swap activation now.", String::from_utf8_lossy(&uuid)),
            Self::RollbackBtrfsMount(uuid) => format!("Remove only the exact Toolbox mount unit for UUID {} after rolling back the swap registration. No fstab edit, unmount, daemon reload or swap deactivation.", String::from_utf8_lossy(&uuid)),
            Self::Arm => format!("Register the prepared and verified swap file as {UNIT} for a future boot. No daemon reload, swapon, fstab edit, or reboot."),
            Self::Rollback => "Remove only the exact Toolbox boot registration. Keep the swap file and existing services; running swap is not stopped and no reboot is requested.".into(),
        }
    }
    pub fn apply(self) -> io::Result<()> {
        let uid = unsafe { libc::geteuid() };
        if uid != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Only an administrator can apply disk swap changes.",
            ));
        }
        protected_dir(Path::new("/run/systemd/system"), uid, 0o022)?;
        let root = Path::new("/");
        match self {
            Self::Prepare(size) => {
                if !SIZES.contains(&size) {
                    return Err(invalid());
                }
                let base = root.join("var/lib");
                protected_dir(&base, uid, 0o022)?;
                if absent(&root.join(DATA)).is_ok() {
                    let parent = fs::OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                        .open(base)?;
                    require_ext4(&parent, Some(size))?;
                }
                let directory = data(root, uid, true)?;
                let locked = lock(&directory)?;
                require_ext4(&locked, Some(size))?;
                prepare(&directory, uid, size, &find_mkswap()?, None)
            }
            Self::PrepareBtrfs(size) | Self::PrepareBtrfsSubvolume(size) => {
                if !SIZES.contains(&size) {
                    return Err(invalid());
                }
                let directory = data(root, uid, false)?;
                let locked = lock(&directory)?;
                let btrfs = find_btrfs()?;
                require_btrfs(
                    &locked,
                    &directory,
                    Some(size),
                    &btrfs,
                    Some(matches!(self, Self::PrepareBtrfsSubvolume(_))),
                )?;
                prepare(&directory, uid, size, &find_mkswap()?, Some(&btrfs))
            }
            Self::InitBtrfsSubvolume(uuid) => init_btrfs_subvolume(&uuid),
            Self::RegisterBtrfsMount(uuid) => mount_unit::register_mounted(&uuid),
            Self::RollbackBtrfsMount(uuid) => mount_unit::rollback(&uuid),
            Self::Arm => {
                let directory = data(root, uid, false)?;
                let locked = lock(&directory)?;
                let (id, mounts) = mount_scope(&locked)?;
                let layout = match fs_name(&mounts, id) {
                    Some("ext4") => {
                        require_ext4(&locked, None)?;
                        validate_ready(&directory, uid, true)?;
                        Layout::Ext4
                    }
                    Some("btrfs") => {
                        let btrfs = find_btrfs()?;
                        require_btrfs(&locked, &directory, None, &btrfs, None)?;
                        validate_ready(&directory, uid, true)?;
                        ready_on_same_mount(&directory, id, uid)?;
                        verify_btrfs_file(&btrfs, &directory.join("ready/swapfile"))?;
                        Layout::Btrfs
                    }
                    _ => {
                        return Err(io::Error::other(
                            "Expected a writable ext4 volume or the supported dedicated Btrfs mount.",
                        ));
                    }
                };
                register_with(root, uid, layout, || {
                    if layout == Layout::Btrfs {
                        let btrfs = find_btrfs()?;
                        require_btrfs(&locked, &directory, None, &btrfs, None)?;
                    }
                    guard_others(root, uid)
                })
            }
            Self::Rollback => rollback(root, uid),
        }
    }
}

fn invalid() -> io::Error {
    io::Error::other(
        "Unexpected existing file, permissions, or swap metadata; no foreign state was adopted.",
    )
}

fn protected_dir(path: &Path, uid: u32, mask: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & mask != 0 || path.canonicalize()? != path {
        return Err(invalid());
    }
    Ok(())
}

fn ensure_dir(path: &Path, uid: u32, mode: u32, mask: u32) -> io::Result<()> {
    match fs::DirBuilder::new().mode(mode).create(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    protected_dir(path, uid, mask)
}

fn data(root: &Path, uid: u32, create: bool) -> io::Result<PathBuf> {
    protected_dir(&root.join("var/lib"), uid, 0o022)?;
    let directory = root.join(DATA);
    if create {
        ensure_dir(&directory, uid, 0o700, 0o077)?;
    } else {
        protected_dir(&directory, uid, 0o077)?;
    }
    Ok(directory)
}

fn lock(directory: &Path) -> io::Result<File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(directory)?;
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "Another Toolbox swap operation is active.",
        ));
    }
    Ok(f)
}

fn fs_name(info: &str, mount_id: u64) -> Option<&str> {
    for l in info.lines() {
        let (left, right) = l.split_once(" - ")?;
        if left.split_ascii_whitespace().next()?.parse::<u64>().ok()? == mount_id {
            return right.split_ascii_whitespace().next();
        }
    }
    None
}

fn mount_scope(dir: &File) -> io::Result<(u64, String)> {
    let fdinfo = fs::read_to_string(format!("/proc/self/fdinfo/{}", dir.as_raw_fd()))?;
    let id = fdinfo
        .lines()
        .find_map(|s| s.strip_prefix("mnt_id:")?.trim().parse().ok())
        .ok_or_else(invalid)?;
    Ok((id, fs::read_to_string("/proc/self/mountinfo")?))
}

fn require_ext4(dir: &File, bytes: Option<u64>) -> io::Result<()> {
    let (id, mounts) = mount_scope(dir)?;
    if fs_name(&mounts, id) != Some("ext4") {
        return Err(io::Error::other(
            "Use prepare only on ext4; dedicated Btrfs uses prepare-btrfs.",
        ));
    }
    require_writable(dir, bytes)
}

fn require_writable(dir: &File, bytes: Option<u64>) -> io::Result<()> {
    let mut buf = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::fstatvfs(dir.as_raw_fd(), buf.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let stat = unsafe { buf.assume_init() };
    if stat.f_flag & libc::ST_RDONLY != 0 {
        return Err(io::Error::other("The swap volume is read-only."));
    }
    if let Some(bytes) = bytes {
        let unit = u128::from(stat.f_frsize.max(1));
        let leave = (u128::from(stat.f_blocks) * unit / 20).max(u128::from(GIB));
        if u128::from(stat.f_bavail) * unit < u128::from(bytes) + leave {
            return Err(io::Error::other(
                "Not enough free space to leave at least 1 GiB or 5% of the filesystem unused.",
            ));
        }
    }
    Ok(())
}

fn btrfs_mount_root<'a>(mounts: &'a str, id: u64, directory: &Path) -> Option<&'a str> {
    mounts.lines().find_map(|line| {
        let (left, right) = line.split_once(" - ")?;
        let mut fields = left.split_ascii_whitespace();
        if fields.next()?.parse::<u64>().ok()? != id {
            return None;
        }
        let root = fields.nth(2)?;
        if Path::new(fields.next()?) != directory
            || right.split_ascii_whitespace().next() != Some("btrfs")
        {
            return None;
        }
        Some(root)
    })
}

fn find_btrfs() -> io::Result<PathBuf> {
    for candidate in ["/usr/bin/btrfs", "/usr/sbin/btrfs"] {
        let path = Path::new(candidate);
        let Ok(path) = path.canonicalize() else {
            continue;
        };
        let m = fs::symlink_metadata(&path)?;
        if [Path::new("/usr/bin/btrfs"), Path::new("/usr/sbin/btrfs")].contains(&path.as_path())
            && m.is_file()
            && m.uid() == 0
            && m.mode() & 0o022 == 0
            && m.mode() & 0o111 != 0
        {
            protected_dir(path.parent().ok_or_else(invalid)?, 0, 0o022)?;
            return Ok(path);
        }
    }
    Err(io::Error::other(
        "A system btrfs-progs 6.1+ installation is required; Toolbox does not install it.",
    ))
}

fn btrfs_output(tool: &Path, arguments: &[&str], target: &Path) -> io::Result<String> {
    let output = Command::new(tool)
        .env_clear()
        .env("LC_ALL", "C")
        .args(arguments)
        .arg(target)
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() || output.stdout.len() > 16_384 {
        return Err(io::Error::other(
            "Btrfs could not verify or create the swap file; check btrfs-progs and volume constraints.",
        ));
    }
    String::from_utf8(output.stdout).map_err(io::Error::other)
}

fn single_device(text: &str) -> bool {
    let mut counts = text
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("Total devices "));
    counts
        .next()
        .and_then(|s| s.split_ascii_whitespace().next())
        == Some("1")
        && counts.next().is_none()
}

fn init_btrfs_subvolume(uuid: &[u8; 36]) -> io::Result<()> {
    use swap_btrfs_subvolume::{
        SUBVOL, TOP, filesystem_uuid, mount_line, valid_uuid, verify_shape,
    };
    let uuid = std::str::from_utf8(uuid).map_err(io::Error::other)?;
    if !valid_uuid(uuid) {
        return Err(invalid());
    }
    let top = Path::new(TOP);
    protected_dir(Path::new("/var/lib"), 0, 0o022)?;
    protected_dir(top, 0, 0o022)?;
    let locked = lock(top)?;
    let tool = find_btrfs()?;
    let (id, mounts) = mount_scope(&locked)?;
    let verify_top = || -> io::Result<()> {
        let pinned = locked.metadata()?;
        let now = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(top)?;
        let m = now.metadata()?;
        let (current_id, current_mounts) = mount_scope(&now)?;
        if m.uid() != 0
            || m.mode() & 0o022 != 0
            || m.dev() != pinned.dev()
            || m.ino() != pinned.ino()
            || current_id != id
            || btrfs_mount_root(&current_mounts, current_id, top) != Some("/")
            || btrfs_output(&tool, &["inspect-internal", "rootid"], top)?.trim() != "5"
        {
            return Err(io::Error::other(
                "Expected the original fixed, writable Btrfs top-level mount (ID 5).",
            ));
        }
        let output = btrfs_output(&tool, &["filesystem", "show", "--raw"], top)?;
        if !single_device(&output)
            || !filesystem_uuid(&output).is_some_and(|actual| actual.eq_ignore_ascii_case(uuid))
        {
            return Err(io::Error::other(
                "The selected single-device Btrfs filesystem UUID does not match.",
            ));
        }
        require_writable(&now, None)
    };
    if btrfs_mount_root(&mounts, id, top) != Some("/") {
        return Err(invalid());
    }
    verify_top()?;
    let destination = top.join(SUBVOL.trim_start_matches('/'));
    // Never adopt or overwrite a foreign subvolume, directory, or link.
    absent(&destination)?;
    let stage = tempfile::Builder::new()
        .prefix(".steamos-toolbox-subvolume-")
        .tempdir_in(top)?
        .keep();
    // Keep interrupted staging private and separate. Retrying never reuses it.
    let staged = stage.join("staged");
    btrfs_output(&tool, &["subvolume", "create"], &staged)?;
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o700))?;
    protected_dir(&staged, 0, 0o077)?;
    if fs::read_dir(&staged)?.next().is_some() {
        return Err(invalid());
    }
    let directory = lock(&staged)?;
    let rootid = btrfs_output(&tool, &["inspect-internal", "rootid"], &staged)?;
    let show = btrfs_output(&tool, &["subvolume", "show"], &staged)?;
    verify_shape(&directory, &rootid, &show)?;
    directory.sync_all()?;
    verify_top()?;
    safe_fs::rename_new(&staged, &destination)?;
    locked.sync_all()?;
    fs::remove_dir(stage)?;
    println!(
        "Created only the private empty subvolume. Review this mount entry separately:\n{}",
        mount_line(uuid)
    );
    Ok(())
}

fn require_btrfs(
    dir: &File,
    directory: &Path,
    bytes: Option<u64>,
    tool: &Path,
    expected_subvolume: Option<bool>,
) -> io::Result<()> {
    let (id, mounts) = mount_scope(dir)?;
    let mounted = btrfs_mount_root(&mounts, id, directory).ok_or_else(invalid)?;
    let subvolume = mounted == swap_btrfs_subvolume::SUBVOL;
    if (!subvolume && mounted != "/") || expected_subvolume.is_some_and(|b| b != subvolume) {
        return Err(io::Error::other(
            "Expected the selected dedicated Btrfs mount or exact swap subvolume.",
        ));
    }
    let rootid = btrfs_output(tool, &["inspect-internal", "rootid"], directory)?;
    let filesystem = btrfs_output(tool, &["filesystem", "show", "--raw"], directory)?;
    if !single_device(&filesystem) {
        return Err(io::Error::other(
            "Swap requires a single-device Btrfs filesystem.",
        ));
    }
    if subvolume {
        let show = btrfs_output(tool, &["subvolume", "show"], directory)?;
        swap_btrfs_subvolume::verify_shape(dir, &rootid, &show)?;
        let uuid = swap_btrfs_subvolume::filesystem_uuid(&filesystem).ok_or_else(invalid)?;
        mount_unit::verify_persistence(uuid, &rootid)?;
    } else if rootid.trim() != "5" {
        return Err(invalid());
    }
    let mut entries = fs::read_dir(directory)?;
    let fits = if bytes.is_some() {
        entries.next().is_none()
    } else {
        entries
            .next()
            .transpose()?
            .is_some_and(|e| e.file_name() == "ready")
            && entries.next().is_none()
    };
    if !fits {
        return Err(io::Error::other(
            "The dedicated Btrfs mount contains unexpected data; nothing was adopted.",
        ));
    }
    require_writable(dir, bytes)
}

fn ready_on_same_mount(directory: &Path, id: u64, uid: u32) -> io::Result<()> {
    for entry in ["ready", "ready/swapfile", "ready/receipt-v1.json"] {
        let f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(directory.join(entry))?;
        let meta = f.metadata()?;
        if mount_scope(&f)?.0 != id || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return Err(invalid());
        }
    }
    Ok(())
}

fn verify_btrfs_file(tool: &Path, file: &Path) -> io::Result<()> {
    let offset = btrfs_output(tool, &["inspect-internal", "map-swapfile", "-r"], file)?;
    if offset.trim().parse::<u64>().is_err() {
        return Err(invalid());
    }
    Ok(())
}

fn absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Existing swap state was not overwritten.",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn owned_file(path: &Path, uid: u32, mode: u32) -> io::Result<File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || m.uid() != uid || m.nlink() != 1 || m.mode() & 0o7777 != mode {
        return Err(invalid());
    }
    Ok(f)
}

fn exact_unit(path: &Path, uid: u32, layout: Option<Layout>) -> io::Result<()> {
    let f = owned_file(path, uid, 0o644)?;
    let mut content = Vec::new();
    f.take(UNIT_TEXT.len().max(BTRFS_UNIT_TEXT.len()) as u64 + 1)
        .read_to_end(&mut content)?;
    if match layout {
        Some(layout) => content != layout.unit().as_bytes(),
        None => content != UNIT_TEXT.as_bytes() && content != BTRFS_UNIT_TEXT.as_bytes(),
    } {
        return Err(invalid());
    }
    Ok(())
}

fn find_mkswap() -> io::Result<PathBuf> {
    for p in ["/usr/sbin/mkswap", "/usr/bin/mkswap"] {
        let Ok(path) = Path::new(p).canonicalize() else {
            continue;
        };
        let m = fs::symlink_metadata(&path)?;
        if [Path::new("/usr/sbin/mkswap"), Path::new("/usr/bin/mkswap")].contains(&path.as_path())
            && m.is_file()
            && m.uid() == 0
            && m.mode() & 0o022 == 0
            && m.mode() & 0o111 != 0
        {
            protected_dir(path.parent().ok_or_else(invalid)?, 0, 0o022)?;
            return Ok(path);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "The system util-linux mkswap executable is unavailable.",
    ))
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Receipt {
    bytes: u64,
    inode: u64,
    uuid: [u8; 16],
    header_sha256: [u8; 32],
}

fn inspect_file(mut swap: File) -> io::Result<Receipt> {
    let m = swap.metadata()?;
    let page =
        usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).map_err(io::Error::other)?;
    if !(2048..=65536).contains(&page)
        || m.len() < page as u64
        || m.blocks().saturating_mul(512) < m.len()
    {
        return Err(invalid());
    }
    // The native version-1 swap label and UUID are part of the first page;
    // never read data pages that may contain private process memory.
    let mut header = vec![0; page];
    swap.seek(SeekFrom::Start(0))?;
    swap.read_exact(&mut header)?;
    if &header[page - 10..] != b"SWAPSPACE2"
        || &header[1052..1052 + LABEL.len()] != LABEL.as_bytes()
    {
        return Err(invalid());
    }
    let version = u32::from_ne_bytes(header[1024..1028].try_into().map_err(io::Error::other)?);
    let last = u32::from_ne_bytes(header[1028..1032].try_into().map_err(io::Error::other)?);
    if version != 1 || u64::from(last) + 1 != m.len() / page as u64 {
        return Err(invalid());
    }
    let uuid = header[1036..1052].try_into().map_err(io::Error::other)?;
    if uuid == [0u8; 16] {
        return Err(invalid());
    }
    Ok(Receipt {
        bytes: m.len(),
        inode: m.ino(),
        uuid,
        header_sha256: Sha256::digest(&header).into(),
    })
}

fn prepare(
    directory: &Path,
    uid: u32,
    size: u64,
    mkswap: &Path,
    btrfs: Option<&Path>,
) -> io::Result<()> {
    let ready = directory.join("ready");
    absent(&ready)?;
    let work = tempfile::Builder::new()
        .prefix(".stage-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(directory)?;
    let swap = work.path().join("swapfile");
    if let Some(btrfs) = btrfs {
        let size = format!("{}G", size / GIB);
        btrfs_output(btrfs, &["filesystem", "mkswapfile", "--size", &size], &swap)?;
        owned_file(&swap, uid, 0o600)?.sync_all()?;
    } else {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&swap)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        // Write every block instead of using truncate() or fallocate(); no sparse/COW files.
        let chunk = vec![0; 1024 * 1024];
        let mut left = size;
        while left != 0 {
            let n = left.min(chunk.len() as u64);
            file.write_all(&chunk[..n as usize])?;
            left -= n;
        }
        file.sync_all()?;
        drop(file);
    }
    if !Command::new(mkswap)
        .env_clear()
        .env("LC_ALL", "C")
        .args(["-L", LABEL, "--"])
        .arg(&swap)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()?
        .success()
    {
        return Err(io::Error::other(
            "mkswap could not initialize the new private file.",
        ));
    }
    if let Some(btrfs) = btrfs {
        verify_btrfs_file(btrfs, &swap)?;
    }
    let swap = owned_file(&swap, uid, 0o600)?;
    swap.sync_all()?;
    let receipt = inspect_file(swap)?;
    if receipt.bytes != size {
        return Err(invalid());
    }
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(work.path().join("receipt-v1.json"))?;
    out.set_permissions(fs::Permissions::from_mode(0o600))?;
    serde_json::to_writer(&mut out, &receipt).map_err(io::Error::other)?;
    out.sync_all()?;
    File::open(work.path())?.sync_all()?;
    safe_fs::rename_new(work.path(), &ready)?;
    File::open(directory)?.sync_all()
}

fn validate_ready(directory: &Path, uid: u32, production: bool) -> io::Result<()> {
    let ready = directory.join("ready");
    protected_dir(&ready, uid, 0o077)?;
    let f = owned_file(&ready.join("receipt-v1.json"), uid, 0o600)?;
    let receipt: Receipt = serde_json::from_reader(f.take(512)).map_err(io::Error::other)?;
    let observed = inspect_file(owned_file(&ready.join("swapfile"), uid, 0o600)?)?;
    if observed != receipt || production && !SIZES.contains(&observed.bytes) {
        return Err(invalid());
    }
    Ok(())
}

fn guard_others(root: &Path, uid: u32) -> io::Result<()> {
    let fstab = root.join("etc/fstab");
    match fs::symlink_metadata(&fstab) {
        Ok(m) if !m.is_file() || m.uid() != uid || m.mode() & 0o022 != 0 || m.len() > 1_048_576 => {
            return Err(invalid());
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(_) => {
            if fs::read_to_string(&fstab)?.lines().any(|l| {
                l.split_ascii_whitespace().next() == Some("/var/lib/steamos_toolbox/ready/swapfile")
            }) {
                return Err(io::Error::other(
                    "The swap path is already present in fstab.",
                ));
            }
        }
    }
    for d in [
        "run/systemd/system",
        "run/systemd/generator",
        "run/systemd/generator.early",
        "run/systemd/generator.late",
        "usr/lib/systemd/system",
        "usr/local/lib/systemd/system",
    ] {
        let base = root.join(d);
        absent(&base.join(UNIT))?;
        absent(&base.join("swap.target.wants").join(UNIT))?;
    }
    Ok(())
}

#[cfg(test)]
fn register(root: &Path, uid: u32, layout: Layout) -> io::Result<()> {
    register_with(root, uid, layout, || Ok(()))
}

fn register_with(
    root: &Path,
    uid: u32,
    layout: Layout,
    verify: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let sys = root.join(SYS);
    let _lock = lock_system(&sys, uid)?;
    verify()?;
    let wants = sys.join("swap.target.wants");
    ensure_dir(&wants, uid, 0o755, 0o022)?;
    let link = wants.join(UNIT);
    absent(&link)?;
    let unit = sys.join(UNIT);
    match fs::symlink_metadata(&unit) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut f = tempfile::NamedTempFile::new_in(&sys)?;
            f.write_all(layout.unit().as_bytes())?;
            f.as_file()
                .set_permissions(fs::Permissions::from_mode(0o644))?;
            f.as_file().sync_all()?;
            f.persist_noclobber(&unit).map_err(|e| e.error)?;
            File::open(&sys)?.sync_all()?;
        }
        Err(e) => return Err(e),
        Ok(_) => exact_unit(&unit, uid, Some(layout))?,
    }
    symlink(LINK_TARGET, &link)?; // atomic create, never replaces an existing symlink
    File::open(wants)?.sync_all()?;
    Ok(())
}

fn lock_system(path: &Path, uid: u32) -> io::Result<File> {
    protected_dir(path, uid, 0o022)?;
    lock(path)
}

fn verified_rollback_link(sys: &Path, uid: u32) -> io::Result<PathBuf> {
    exact_unit(&sys.join(UNIT), uid, None)?;
    let wants = sys.join("swap.target.wants");
    protected_dir(&wants, uid, 0o022)?;
    let link = wants.join(UNIT);
    let m = fs::symlink_metadata(&link)?;
    if !m.is_symlink() || m.uid() != uid || fs::read_link(&link)? != Path::new(LINK_TARGET) {
        return Err(invalid());
    }
    Ok(link)
}

pub(crate) fn reset_candidate(root: &Path, uid: u32) -> io::Result<bool> {
    let sys = root.join(SYS);
    let link = sys.join("swap.target.wants").join(UNIT);
    match fs::symlink_metadata(&link) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        Ok(_) => {
            protected_dir(&sys, uid, 0o022)?;
            verified_rollback_link(&sys, uid)?;
            Ok(true)
        }
    }
}

pub(crate) fn rollback(root: &Path, uid: u32) -> io::Result<()> {
    let sys = root.join(SYS);
    let _lock = lock_system(&sys, uid)?;
    let link = verified_rollback_link(&sys, uid)?;
    fs::remove_file(&link)?;
    File::open(link.parent().ok_or_else(invalid)?)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn memory_reset_fixture(root: &Path, uid: u32) -> io::Result<PathBuf> {
    register(root, uid, Layout::Ext4)?;
    Ok(root.join(SYS).join("swap.target.wants").join(UNIT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn btrfs_scope_requires_an_exact_top_level_mount_and_one_device() {
        let path = Path::new("/var/lib/steamos_toolbox");
        let line = "7 1 7:0 / /var/lib/steamos_toolbox rw - btrfs /dev/loop0 rw";
        assert_eq!(btrfs_mount_root(line, 7, path), Some("/"));
        assert_eq!(btrfs_mount_root(line, 8, path), None);
        assert_eq!(
            btrfs_mount_root(&line.replace(" / /var", " /@home /var"), 7, path),
            Some("/@home")
        );
        assert_eq!(
            btrfs_mount_root(&line.replace("btrfs", "ext4"), 7, path),
            None
        );
        assert!(single_device(
            "Label: none  uuid: example\n	Total devices 1 FS bytes used 32\n"
        ));
        assert!(!single_device("Total devices 1\nTotal devices 1\n"));
        assert!(!single_device("Total devices 2\n"));
        assert!(
            Layout::Btrfs
                .unit()
                .contains("ConditionPathIsMountPoint=/var/lib/steamos_toolbox")
        );
        assert!(!Layout::Ext4.unit().contains("ConditionPathIsMountPoint"));
    }

    #[test]
    fn registering_and_undoing_leaves_other_state_and_never_adopts_foreign_unit() {
        let root = tempfile::tempdir().unwrap();
        let conf = root.path().join(SYS);
        fs::create_dir_all(&conf).unwrap();
        let id = unsafe { libc::geteuid() };
        let unit = conf.join(UNIT);
        fs::write(&unit, "foreign").unwrap();
        assert!(register(root.path(), id, Layout::Ext4).is_err());
        assert_eq!(fs::read_to_string(&unit).unwrap(), "foreign");
        fs::remove_file(&unit).unwrap();
        let link = conf.join("swap.target.wants").join(UNIT);
        register(root.path(), id, Layout::Ext4).unwrap();
        assert_eq!(fs::read_link(&link).unwrap(), Path::new(LINK_TARGET));
        assert!(register(root.path(), id, Layout::Ext4).is_err());
        rollback(root.path(), id).unwrap();
        assert!(!link.is_symlink());
        assert!(unit.is_file());
        register(root.path(), id, Layout::Ext4).unwrap();
        fs::remove_file(&link).unwrap();
        symlink("../other.swap", &link).unwrap();
        assert!(rollback(root.path(), id).is_err());
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("../other.swap"));
        fs::write(
            root.path().join("etc/fstab"),
            "/var/lib/steamos_toolbox/ready/swapfile none swap defaults 0 0\n",
        )
        .unwrap();
        assert!(guard_others(root.path(), id).is_err());
        assert_eq!(
            fs_name("7 1 8:1 / / rw - ext4 /dev/a rw\n", 7),
            Some("ext4")
        );
        assert_eq!(
            fs_name("7 1 8:1 / / rw - btrfs /dev/a rw\n", 7),
            Some("btrfs")
        );
    }

    #[test]
    #[ignore = "exercise the host util-linux tool on disposable bytes, never swapon"]
    fn real_swap_header_is_prepared_and_tampering_is_rejected() {
        let path = tempfile::tempdir().unwrap();
        let id = unsafe { libc::geteuid() };
        let bytes = 16 * 1024 * 1024;
        // The test executes as the ordinary user. Some dev containers remap the
        // ownership of distribution binaries; never relax production root checks.
        let mkswap = ["/usr/sbin/mkswap", "/usr/bin/mkswap"]
            .into_iter()
            .map(Path::new)
            .find(|p| p.is_file())
            .expect("install util-linux for this opt-in test");
        prepare(path.path(), id, bytes, mkswap, None).unwrap();
        validate_ready(path.path(), id, false).unwrap();
        assert!(validate_ready(path.path(), id, true).is_err());
        assert!(prepare(path.path(), id, bytes, mkswap, None).is_err());
        let file = path.path().join("ready/swapfile");
        let mut altered = fs::OpenOptions::new().write(true).open(file).unwrap();
        // Alter only an unused byte in the header, leaving label, UUID and magic intact.
        altered.seek(SeekFrom::Start(1100)).unwrap();
        altered.write_all(&[123]).unwrap();
        assert!(validate_ready(path.path(), id, false).is_err());
        fs::write(path.path().join("ready/receipt-v1.json"), "{}").unwrap();
        assert!(validate_ready(path.path(), id, false).is_err());
    }
}
