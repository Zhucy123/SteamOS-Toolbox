//! Fixed-file, next-boot ZRAM policy. No service starts, swapoff, or device changes.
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
    Set(zram::Profile),
    Rollback,
    Restore,
}

impl Operation {
    pub fn parse(args: &[String]) -> Result<Self, &'static str> {
        match args {
            [kind, profile] if kind == "set" => zram::Profile::parse(profile).map(Self::Set),
            [kind] if kind == "rollback" => Ok(Self::Rollback),
            [kind] if kind == "restore" => Ok(Self::Restore),
            _ => Err("Use set conservative|balanced, rollback, or restore."),
        }
    }

    pub fn describe(self) -> String {
        match self {
            Self::Set(p) => format!(
                "Create only /etc/{DROP_DIR}/{DROP_IN} for an existing generated zram0 swap device. Cap virtual size at {} MiB or half of RAM, whichever is lower. Does not change swap priority or compression. Takes effect on a future boot; never reloads services.",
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
            Self::Set(p) => Some(proposal(p)),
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
        if matches!(self, Self::Set(_) | Self::Restore) {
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
        apply_at(Path::new("/"), 0, self)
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

fn proposal(profile: zram::Profile) -> String {
    // Both older and current upstream generators recognize this sizing pair.
    // Modern zram-size expressions alone are silently ignored by the old parser.
    format!(
        "# Managed by SteamOS Toolbox; edit outside this file.\n[zram0]\nzram-fraction = 0.5\nmax-zram-size = {}\n",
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

fn exact(path: &Path, uid: u32) -> io::Result<()> {
    let bytes = protected_bytes(path, uid, true)?;
    if [zram::Profile::Conservative, zram::Profile::Balanced]
        .into_iter()
        .any(|p| proposal(p).as_bytes() == bytes)
    {
        Ok(())
    } else {
        Err(io::Error::other(
            "File is not an unchanged Toolbox profile; no changes made.",
        ))
    }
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

fn apply_at(root: &Path, uid: u32, op: Operation) -> io::Result<()> {
    let sys = root.join("etc/systemd");
    owned_dir(&sys, uid)?;
    let folder = root.join("etc").join(DROP_DIR);
    if matches!(op, Operation::Set(_)) {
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
    match op {
        Operation::Set(profile) => {
            absent(&active)?;
            absent(&backup)?;
            let mut stage = tempfile::NamedTempFile::new_in(&fd)?;
            stage.write_all(proposal(profile).as_bytes())?;
            stage
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o644))?;
            stage.as_file().sync_all()?;
            stage.persist_noclobber(&active).map_err(|e| e.error)?;
        }
        Operation::Rollback => {
            exact(&active, uid)?;
            safe_fs::rename_new(&active, &backup)?;
        }
        Operation::Restore => {
            exact(&backup, uid)?;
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
            proposal(zram::Profile::Balanced).as_bytes()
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
}
