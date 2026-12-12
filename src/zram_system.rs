//! Fixed-file, next-boot ZRAM policy. No service starts, swapoff, or device changes.
mod component;
use crate::{safe_fs, zram};
use std::{
    fs,
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

const DROP_IN: &str = "90-steamos-toolbox.conf";
const PARKED: &str = ".90-steamos-toolbox.parked";
const ROOTS: [&str; 4] = ["etc", "run", "usr/local/lib", "usr/lib"];
const DROP_DIR: &str = "systemd/zram-generator.conf.d";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    InstallGenerator,
    RemoveGenerator,
    Set(zram::Profile),
    Bootstrap(zram::Profile),
    Rollback,
    Restore,
}

impl Operation {
    pub fn parse(args: &[String]) -> Result<Self, &'static str> {
        match args {
            [kind] if kind == "install-generator" => Ok(Self::InstallGenerator),
            [kind] if kind == "remove-generator" => Ok(Self::RemoveGenerator),
            [kind, profile] if kind == "set" => zram::Profile::parse(profile).map(Self::Set),
            [kind, profile] if kind == "bootstrap" => {
                zram::Profile::parse(profile).map(Self::Bootstrap)
            }
            [kind] if kind == "rollback" => Ok(Self::Rollback),
            [kind] if kind == "restore" => Ok(Self::Restore),
            _ => Err("Use set or bootstrap conservative|balanced, rollback, or restore."),
        }
    }

    pub fn describe(self) -> String {
        match self {
            Self::InstallGenerator=>"Install only the fixed Arch 1.2.1-1 binary from standard input and its setup unit under /etc/systemd on a blank system. Requires glibc 2.39+. No profile, activation or reload.".into(),
            Self::RemoveGenerator=>"Remove only the offline Toolbox generator and setup unit after rollback, with no active ZRAM device or configuration.".into(),
            Self::Set(p) => format!(
                "Create only /etc/{DROP_DIR}/{DROP_IN} for an existing generated zram0 swap device. Cap virtual size at {} MiB or half of RAM, whichever is lower. Does not change swap priority or compression. Takes effect on a future boot; never reloads services.",
                p.cap_mib()
            ),
            Self::Bootstrap(p) => format!(
                "Prepare an initial zram0 for a future boot only where zram-generator is already installed and no competing ZRAM policy or initialized device exists. A single kernel-exposed, unused zram0 is allowed. Cap at {} MiB or half of RAM. Never loads a module or activates swap now.",
                p.cap_mib()
            ),
            Self::Rollback => format!(
                "Move only the exact Toolbox /etc/{DROP_DIR}/{DROP_IN} to a retained backup. Existing swap stays unchanged until a future boot."
            ),
            Self::Restore => format!(
                "Restore only the checked Toolbox backup as /etc/{DROP_DIR}/{DROP_IN}. Does not overwrite any file or alter live swap."
            ),
        }
    }

    pub fn proposed_config(self) -> Option<String> {
        match self {
            Self::Set(p) => Some(proposal(p, false)),
            Self::Bootstrap(p) => Some(proposal(p, true)),
            _ => None,
        }
    }

    pub fn apply(self) -> io::Result<()> {
        if unsafe { libc::geteuid() } != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Only an administrator can apply the system profile. No changes made.",
            ));
        }
        if matches!(self, Self::InstallGenerator | Self::RemoveGenerator) {
            return component::apply(self == Self::InstallGenerator);
        }
        let root = Path::new("/");
        let restore_bootstrap = if self == Self::Restore {
            owned_dir(&root.join("etc").join(DROP_DIR), 0)?;
            profile_kind(&root.join("etc").join(DROP_DIR).join(PARKED), 0)?
        } else {
            false
        };
        if matches!(self, Self::Bootstrap(_)) || restore_bootstrap {
            pristine_runtime(root, 0)?;
        } else if matches!(self, Self::Set(_) | Self::Restore) {
            // Require a currently generated *swap*, not a zram device used as a mount.
            let unit = Path::new("/run/systemd/generator/dev-zram0.swap");
            owned_dir(unit.parent().unwrap(), 0)?;
            let generated = protected_bytes(unit, 0, false)?;
            if !zram::generator_present() || !generated_unit(&generated) {
                return Err(io::Error::other(
                    "Expected an existing zram0 swap managed by zram-generator.",
                ));
            }
        }
        apply_at(root, 0, self)
    }
}

fn generated_unit(bytes: &[u8]) -> bool {
    let Ok(s) = std::str::from_utf8(bytes) else {
        return false;
    };
    s.lines().any(|x| x.trim() == "[Swap]")
        && s.lines().any(|x| x.trim() == "What=/dev/zram0")
        && s.lines().any(|x| {
            x.trim().strip_prefix("Requires=").is_some_and(|v| {
                v.split_ascii_whitespace()
                    .any(|u| u == "systemd-zram-setup@zram0.service")
            })
        })
}

fn proposal(profile: zram::Profile, bootstrap: bool) -> String {
    // Both older and current upstream generators recognize this sizing pair.
    // Modern zram-size expressions alone are silently ignored by the old parser.
    let mark = if bootstrap {
        "# Initial configuration; no previous zram0 policy.\n"
    } else {
        ""
    };
    format!(
        "# Managed by SteamOS Toolbox; edit outside this file.\n{mark}[zram0]\nzram-fraction = 0.5\nmax-zram-size = {}\n",
        profile.cap_mib()
    )
}

fn owned_dir(path: &Path, uid: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 || path.canonicalize()? != path {
        return Err(io::Error::other(
            "Expected a real, protected administrator-owned configuration directory.",
        ));
    }
    Ok(())
}

fn protected_bytes(path: &Path, uid: u32, single_link: bool) -> io::Result<Vec<u8>> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    const CAP: u64 = 16 * 1024;
    if !m.is_file()
        || m.uid() != uid
        || m.mode() & 0o022 != 0
        || m.len() > CAP
        || (single_link && m.nlink() != 1)
    {
        return Err(io::Error::other(
            "Expected a small, protected administrator-owned file.",
        ));
    }
    let mut bytes = Vec::new();
    f.take(CAP + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != m.len() {
        return Err(io::Error::other(
            "Configuration changed while being checked.",
        ));
    }
    Ok(bytes)
}

fn profile_kind(path: &Path, uid: u32) -> io::Result<bool> {
    let bytes = protected_bytes(path, uid, true)?;
    for bootstrap in [false, true] {
        if [zram::Profile::Conservative, zram::Profile::Balanced]
            .into_iter()
            .any(|p| proposal(p, bootstrap).as_bytes() == bytes)
        {
            return Ok(bootstrap);
        }
    }
    Err(io::Error::other(
        "File is not an unchanged Toolbox profile; no changes made.",
    ))
}

// Reject masks, local overrides and legacy managers instead of assuming which
// service will win on a future boot. Only paths provided by system packages.
fn pristine_runtime(root: &Path, uid: u32) -> io::Result<()> {
    if component::present(root, uid)? {
        return clean_policy(root, uid, true);
    }
    for base in ["run", "etc"] {
        absent(
            &root
                .join(base)
                .join("systemd/system-generators/zram-generator"),
        )?;
    }
    let mut packaged = false;
    for base in ["usr/local/lib", "usr/lib"] {
        let path = root
            .join(base)
            .join("systemd/system-generators/zram-generator");
        match fs::symlink_metadata(&path) {
            Ok(m) => {
                owned_dir(path.parent().unwrap(), uid)?;
                if !m.is_file()
                    || m.uid() != uid
                    || m.mode() & 0o022 != 0
                    || m.mode() & 0o111 == 0
                    || m.len() == 0
                {
                    return Err(io::Error::other(
                        "Unverified system zram-generator executable.",
                    ));
                }
                packaged = true;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    if !packaged {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Install zram-generator from the system distributor first; no files were changed.",
        ));
    }
    let template = ["usr/local/lib", "usr/lib"].into_iter().any(|base| {
        let p = root
            .join(base)
            .join("systemd/system/systemd-zram-setup@.service");
        p.parent()
            .is_some_and(|parent| owned_dir(parent, uid).is_ok())
            && protected_bytes(&p, uid, false).is_ok_and(|content| !content.is_empty())
    });
    if !template {
        return Err(io::Error::other(
            "The packaged systemd ZRAM setup service is missing.",
        ));
    }
    clean_policy(root, uid, false)
}

fn clean_policy(root: &Path, uid: u32, managed: bool) -> io::Result<()> {
    owned_dir(&root.join("run/systemd/system"), uid)?;
    absent(&root.join("run/systemd/system-generators/zram-generator"))?;
    let mut cmdline = Vec::new();
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join("proc/cmdline"))?
        .take(16385)
        .read_to_end(&mut cmdline)?;
    if cmdline.len() > 16384 {
        return Err(io::Error::other("Cannot verify the kernel command line."));
    }
    if String::from_utf8_lossy(&cmdline)
        .split_ascii_whitespace()
        .any(|p| p == "systemd.zram" || p.starts_with("systemd.zram="))
    {
        return Err(io::Error::other(
            "ZRAM is controlled by the current kernel command line.",
        ));
    }
    check_kernel_devices(root, uid)?;
    let fstab = root.join("etc/fstab");
    if let Some(bytes) = optional_bytes(&fstab, uid)? {
        if String::from_utf8_lossy(&bytes).lines().any(|line| {
            line.split_ascii_whitespace()
                .next()
                .is_some_and(|first| !first.starts_with('#') && first.contains("zram"))
        }) {
            return Err(io::Error::other(
                "An existing fstab ZRAM entry prevents initial setup.",
            ));
        }
    }
    for base in [
        "etc/systemd/system",
        "run/systemd/system",
        "run/systemd/generator",
        "run/systemd/generator.early",
        "run/systemd/generator.late",
        "usr/local/lib/systemd/system",
        "usr/lib/systemd/system",
    ] {
        let dir = root.join(base);
        for unit in [
            "dev-zram0.swap",
            "dev-zram0.swap.d",
            "dev-zram0.swap.wants",
            "swap.target.wants/dev-zram0.swap",
            "swap.target.requires/dev-zram0.swap",
            "systemd-zram-setup@zram0.service",
            "systemd-zram-setup@zram0.service.d",
            "zram-swap.service",
            "zramswap.service",
            "zram.service",
            "multi-user.target.wants/zram-swap.service",
            "multi-user.target.wants/zramswap.service",
        ] {
            absent(&dir.join(unit))?;
        }
        if base.starts_with("etc/") || base.starts_with("run/") {
            if !managed || !base.starts_with("etc/") {
                absent(&dir.join("systemd-zram-setup@.service"))?;
            }
            absent(&dir.join("systemd-zram-setup@.service.d"))?;
        }
    }
    Ok(())
}

/// Some kernels expose a zero-sized virtual zram0 as soon as the module is
/// loaded. It is not a formatted or active block device. Guard the genuine
/// sysfs location and check it read-only; all other devices remain conflicts.
fn check_kernel_devices(root: &Path, uid: u32) -> io::Result<()> {
    let zero = |path: &Path| -> io::Result<bool> {
        // sysfs reports a nominal file length, not the bytes returned by read.
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let m = file.metadata()?;
        if !m.is_file() || m.uid() != uid || m.mode() & 0o022 != 0 {
            return Err(io::Error::other("Unrecognized zram sysfs attribute."));
        }
        let mut bytes = Vec::new();
        file.take(17).read_to_end(&mut bytes)?;
        Ok(bytes == b"0\n" || bytes == b"0")
    };

    for dev in fs::read_dir(root.join("sys/block"))? {
        let entry = dev?;
        let name = entry.file_name();
        if !name.as_encoded_bytes().starts_with(b"zram") {
            continue;
        }
        let sysfs = root.join("sys/devices/virtual/block/zram0");
        if name != "zram0"
            || !entry.file_type()?.is_symlink()
            || entry.path().canonicalize()? != sysfs
            || !zero(&sysfs.join("initstate"))?
            || !zero(&sysfs.join("disksize"))?
            || !zero(&sysfs.join("initstate"))?
        {
            return Err(io::Error::other(
                "An existing initialized or unrecognized ZRAM device prevents initial setup.",
            ));
        }
    }
    Ok(())
}

fn optional_bytes(path: &Path, uid: u32) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        Ok(_) => protected_bytes(path, uid, false).map(Some),
    }
}

fn bootstrap_conflicts(root: &Path, uid: u32, logical: &Path) -> io::Result<()> {
    for base in ROOTS {
        let sys = root.join(base).join("systemd");
        absent(&sys.join("zram-generator.conf"))?;
        let dir = root.join(base).join(DROP_DIR);
        match fs::symlink_metadata(&dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            Ok(_) => owned_dir(&dir, uid)?,
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.path() != logical && entry.file_name().as_encoded_bytes().ends_with(b".conf") {
                return Err(io::Error::other(
                    "An existing ZRAM configuration prevents initial setup.",
                ));
            }
        }
    }
    Ok(())
}

fn absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Existing profile or backup was not overwritten.",
        )),
    }
}

fn conflicts(root: &Path, uid: u32, our: &Path) -> io::Result<()> {
    // Conservative: a later .conf, or the same basename at another priority, could
    // shadow the proposed zram-size. Never assume its contents or follow a mask/symlink.
    for base in ROOTS {
        let folder = root.join(base).join(DROP_DIR);
        match fs::symlink_metadata(&folder) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            Ok(_) => owned_dir(&folder, uid)?,
        }
        for entry in fs::read_dir(&folder)? {
            let ent = entry?;
            if ent.path() == our {
                continue;
            }
            let name = ent.file_name();
            let name = name.as_encoded_bytes();
            if name.ends_with(b".conf") && name >= DROP_IN.as_bytes() {
                return Err(io::Error::other(format!(
                    "A competing ZRAM profile exists: {}",
                    ent.path().display()
                )));
            }
        }
    }
    Ok(())
}

pub(crate) fn reset_candidate(root: &Path, uid: u32) -> io::Result<bool> {
    let folder = root.join("etc").join(DROP_DIR);
    let active = folder.join(DROP_IN);
    match fs::symlink_metadata(&active) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        Ok(_) => {
            owned_dir(&root.join("etc/systemd"), uid)?;
            owned_dir(&folder, uid)?;
            profile_kind(&active, uid)?;
            absent(&folder.join(PARKED))?;
            Ok(true)
        }
    }
}

pub(crate) fn apply_at(root: &Path, uid: u32, op: Operation) -> io::Result<()> {
    let sys = root.join("etc/systemd");
    owned_dir(&sys, uid)?;
    let folder = root.join("etc").join(DROP_DIR);
    if matches!(op, Operation::Bootstrap(_)) {
        bootstrap_conflicts(root, uid, &folder.join(DROP_IN))?;
    }
    if matches!(op, Operation::Set(_) | Operation::Bootstrap(_)) {
        match fs::DirBuilder::new().mode(0o755).create(&folder) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    owned_dir(&folder, uid)?;
    let pinned = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&folder)?;
    if unsafe { libc::flock(pinned.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "Another ZRAM profile operation is active.",
        ));
    }
    let logical = folder.join(DROP_IN);
    if !matches!(op, Operation::Rollback) {
        conflicts(root, uid, &logical)?;
    }
    let fd = PathBuf::from(format!("/proc/self/fd/{}", pinned.as_raw_fd()));
    let active = fd.join(DROP_IN);
    let backup = fd.join(PARKED);
    let bootstrap = match op {
        Operation::Bootstrap(_) => true,
        Operation::Restore => profile_kind(&backup, uid)?,
        _ => false,
    };
    if bootstrap {
        bootstrap_conflicts(root, uid, &logical)?;
    }
    match op {
        Operation::InstallGenerator | Operation::RemoveGenerator => {
            return Err(io::Error::other("Use the dedicated generator operation."));
        }
        Operation::Set(profile) | Operation::Bootstrap(profile) => {
            absent(&active)?;
            absent(&backup)?;
            let mut stage = tempfile::NamedTempFile::new_in(&fd)?;
            stage.write_all(proposal(profile, bootstrap).as_bytes())?;
            stage
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o644))?;
            stage.as_file().sync_all()?;
            stage.persist_noclobber(&active).map_err(|e| e.error)?;
        }
        Operation::Rollback => {
            profile_kind(&active, uid)?;
            safe_fs::rename_new(&active, &backup)?;
        }
        Operation::Restore => {
            safe_fs::rename_new(&backup, &active)?;
        }
    }
    pinned.sync_all()?;
    fs::File::open(&sys)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn settings_change_only_owned_drop_in_and_keep_a_reversible_copy() {
        let root = tempfile::tempdir().unwrap();
        let sys = root.path().join("etc/systemd");
        fs::create_dir_all(&sys).unwrap();
        let vendor = sys.join("zram-generator.conf");
        fs::write(&vendor, "[zram0]\ncompression-algorithm=lz4\n").unwrap();
        let old = fs::read(&vendor).unwrap();
        let uid = unsafe { libc::geteuid() };
        let set = Operation::Set(zram::Profile::Balanced);
        let active = sys.join("zram-generator.conf.d").join(DROP_IN);
        apply_at(root.path(), uid, set).unwrap();
        assert_eq!(
            fs::read(&active).unwrap(),
            proposal(zram::Profile::Balanced, false).as_bytes()
        );
        assert!(apply_at(root.path(), uid, set).is_err());
        apply_at(root.path(), uid, Operation::Rollback).unwrap();
        assert!(!active.exists());
        assert!(apply_at(root.path(), uid, set).is_err());
        apply_at(root.path(), uid, Operation::Restore).unwrap();
        assert!(active.exists());
        fs::write(&active, "administrator change").unwrap();
        assert!(apply_at(root.path(), uid, Operation::Rollback).is_err());
        assert_eq!(fs::read(&active).unwrap(), b"administrator change");
        assert_eq!(fs::read(vendor).unwrap(), old);
    }

    #[test]
    fn conflicts_symlinks_and_non_zram_service_evidence_refuse_changes() {
        let root = tempfile::tempdir().unwrap();
        let system = root.path().join("etc/systemd");
        fs::create_dir_all(&system).unwrap();
        let path = root.path().join("etc").join(DROP_DIR);
        let outside = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let req = Operation::Set(zram::Profile::Conservative);
        symlink(outside.path(), &path).unwrap();
        assert!(apply_at(root.path(), uid, req).is_err());
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
        fs::remove_file(&path).unwrap();
        let competing = root.path().join("run").join(DROP_DIR);
        fs::create_dir_all(&competing).unwrap();
        fs::write(competing.join("99-other.conf"), b"[zram0]\nzram-size=10").unwrap();
        assert!(apply_at(root.path(), uid, req).is_err());
        assert!(!path.join(DROP_IN).exists());
        assert!(!generated_unit(b"[Mount]\nWhat=/dev/zram0\n"));
        assert!(generated_unit(
            b"[Unit]\nRequires=systemd-zram-setup@zram0.service\n[Swap]\nWhat=/dev/zram0\n"
        ));
    }
    #[test]
    fn initial_profile_refuses_all_vendor_configs_and_supports_exact_rollback_restore() {
        let root = tempfile::tempdir().unwrap();
        let sys = root.path().join("etc/systemd");
        let vendor = root.path().join("usr/lib").join(DROP_DIR);
        fs::create_dir_all(&sys).unwrap();
        fs::create_dir_all(&vendor).unwrap();
        let uid = unsafe { libc::geteuid() };
        let op = Operation::Bootstrap(zram::Profile::Conservative);
        let active = root.path().join("etc").join(DROP_DIR).join(DROP_IN);
        fs::write(vendor.join("10-vendor.conf"), "[zram1]\n").unwrap();
        assert!(apply_at(root.path(), uid, op).is_err());
        assert!(!active.exists());
        fs::remove_file(vendor.join("10-vendor.conf")).unwrap();
        apply_at(root.path(), uid, op).unwrap();
        assert!(profile_kind(&active, uid).unwrap());
        apply_at(root.path(), uid, Operation::Rollback).unwrap();
        fs::write(sys.join("zram-generator.conf"), "[zram0]\n").unwrap();
        assert!(apply_at(root.path(), uid, Operation::Restore).is_err());
        assert!(!active.exists());
        fs::remove_file(sys.join("zram-generator.conf")).unwrap();
        apply_at(root.path(), uid, Operation::Restore).unwrap();
        assert!(profile_kind(&active, uid).unwrap());
    }

    #[test]
    fn permits_one_genuine_idle_kernel_device_but_never_adopts_an_initialized_one() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let uid = unsafe { libc::geteuid() };
        let dev = root.join("sys/devices/virtual/block/zram0");
        let items = root.join("sys/block");
        fs::create_dir_all(&dev).unwrap();
        fs::create_dir_all(&items).unwrap();
        symlink("../devices/virtual/block/zram0", items.join("zram0")).unwrap();
        fs::write(dev.join("initstate"), "0\n").unwrap();
        fs::write(dev.join("disksize"), "0\n").unwrap();
        check_kernel_devices(&root, uid).unwrap();
        fs::write(dev.join("disksize"), "4096\n").unwrap();
        assert!(check_kernel_devices(&root, uid).is_err());
        fs::write(dev.join("disksize"), "0\n").unwrap();
        fs::write(dev.join("initstate"), "1\n").unwrap();
        assert!(check_kernel_devices(&root, uid).is_err());
        fs::write(dev.join("initstate"), "0\n").unwrap();
        symlink("../devices/virtual/block/zram0", items.join("zram1")).unwrap();
        assert!(check_kernel_devices(&root, uid).is_err());
        fs::remove_file(items.join("zram1")).unwrap();
        fs::remove_file(dev.join("initstate")).unwrap();
        symlink("disksize", dev.join("initstate")).unwrap();
        assert!(check_kernel_devices(&root, uid).is_err());
        assert_eq!(fs::read(dev.join("disksize")).unwrap(), b"0\n");
    }

    #[test]
    fn pristine_check_rejects_masks_kernel_policy_devices_and_foreign_units() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let uid = unsafe { libc::geteuid() };
        for dir in [
            "run/systemd/system",
            "etc/systemd/system-generators",
            "usr/lib/systemd/system-generators",
            "usr/lib/systemd/system",
            "sys/block",
            "proc",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("proc/cmdline"), "quiet").unwrap();
        assert!(pristine_runtime(root, uid).is_err());
        let binary = root.join("usr/lib/systemd/system-generators/zram-generator");
        fs::write(&binary, "# dummy fixture; never run").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            root.join("usr/lib/systemd/system/systemd-zram-setup@.service"),
            "[Service]\n",
        )
        .unwrap();
        assert!(pristine_runtime(root, uid).is_ok());
        let mask = root.join("etc/systemd/system-generators/zram-generator");
        symlink("/dev/null", &mask).unwrap();
        assert!(pristine_runtime(root, uid).is_err());
        fs::remove_file(mask).unwrap();
        fs::write(root.join("proc/cmdline"), "quiet systemd.zram=0").unwrap();
        assert!(pristine_runtime(root, uid).is_err());
        fs::write(root.join("proc/cmdline"), "quiet").unwrap();
        let dev = root.join("sys/block/zram0");
        fs::create_dir(&dev).unwrap();
        assert!(pristine_runtime(root, uid).is_err());
        fs::remove_dir(dev).unwrap();
        fs::write(root.join("run/systemd/system/dev-zram0.swap"), "[Swap]\n").unwrap();
        assert!(pristine_runtime(root, uid).is_err());
    }
}
