//! One scoped, reversible transaction at the fixed system hosts path.
use crate::{hosts, safe_fs};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::Path,
};

const STATE: &str = ".steamos-toolbox-hosts";
const RECEIPT: &str = "receipt-v1.json";
const PEER: &str = "other-hosts";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Clean,
    Rollback,
}
impl Operation {
    pub fn parse(args: &[String]) -> Result<Self, &'static str> {
        match args {
            [op] if op == "clean" => Ok(Self::Clean),
            [op] if op == "rollback" => Ok(Self::Rollback),
            _ => Err("Use hosts clean or hosts rollback; no paths are accepted."),
        }
    }
    pub fn describe(self) -> &'static str {
        match self {
            Self::Clean => {
                "Remove only the legacy Steam aliases from /etc/hosts, without adding mappings or flushing DNS. Keep the original privately for rollback."
            }
            Self::Rollback => {
                "Restore the exact original /etc/hosts only if the live file still matches this Toolbox transaction. No DNS flush."
            }
        }
    }
    pub fn apply(self) -> io::Result<bool> {
        if unsafe { libc::geteuid() } != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Only an administrator can change system hosts.",
            ));
        }
        let etc = Path::new("/etc");
        if etc.canonicalize()? != etc {
            return Err(unexpected());
        }
        run(etc, 0, self)
    }
}

/// Non-privileged review. Never follows links or opens the private receipt.
/// Equality also covers edits that would leave the alias count unchanged.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Review {
    pub aliases: usize,
    pub has_transaction: bool,
    digest: [u8; 32],
}

pub fn review() -> io::Result<Review> {
    review_at(Path::new("/etc"), 0)
}

fn review_at(etc: &Path, uid: u32) -> io::Result<Review> {
    let parent = dir(etc, uid, false)?;
    let (before, _, live_mount) = read(&etc.join("hosts"), uid, false)?;
    if live_mount != mount_id(&parent)? {
        return Err(unexpected());
    }
    let has_transaction = match fs::symlink_metadata(etc.join(STATE)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Ok(m) if m.is_dir() && m.uid() == uid && m.mode() & 0o7777 == 0o700 => true,
        Ok(_) => return Err(unexpected()),
        Err(e) => return Err(e),
    };
    Ok(Review {
        aliases: hosts::checked_cleanup(&before)?.1,
        has_transaction,
        digest: sha(&before),
    })
}

fn unexpected() -> io::Error {
    io::Error::other(
        "Unexpected hosts state, ownership, permissions or attributes. No external changes were adopted.",
    )
}
fn dir(path: &Path, uid: u32, private: bool) -> io::Result<File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    let m = f.metadata()?;
    if m.uid() != uid
        || if private {
            m.mode() & 0o7777 != 0o700
        } else {
            m.mode() & 0o7022 != 0
        }
    {
        return Err(unexpected());
    }
    Ok(f)
}

fn mount_id(file: &File) -> io::Result<u64> {
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
    info.lines()
        .find_map(|line| line.strip_prefix("mnt_id:")?.trim().parse().ok())
        .ok_or_else(unexpected)
}

fn read(path: &Path, uid: u32, receipt: bool) -> io::Result<(Vec<u8>, fs::Metadata, u64)> {
    let mut f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    let limit = if receipt { 1024 } else { hosts::CAP };
    if !m.is_file()
        || m.uid() != uid
        || m.nlink() != 1
        || m.len() > limit
        || (if receipt {
            m.mode() & 0o7777 != 0o600
        } else {
            m.mode() & 0o7133 != 0 || m.mode() & 0o400 == 0
        })
    {
        return Err(unexpected());
    }
    // Refuse ACLs, SELinux labels and other xattrs rather than stripping them
    // while replacing the managed file. No writes on unsupported systems.
    let attributes = unsafe { libc::flistxattr(f.as_raw_fd(), std::ptr::null_mut(), 0) };
    if attributes != 0 {
        return Err(unexpected());
    }
    let mut bytes = Vec::new();
    std::io::Read::by_ref(&mut f)
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != m.len() || !unchanged(&m, &f.metadata()?) {
        return Err(unexpected());
    }
    Ok((bytes, m, mount_id(&f)?))
}

fn unchanged(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    a.dev() == b.dev()
        && a.ino() == b.ino()
        && a.ctime() == b.ctime()
        && a.ctime_nsec() == b.ctime_nsec()
        && a.mtime() == b.mtime()
        && a.mtime_nsec() == b.mtime_nsec()
        && a.mode() == b.mode()
        && a.uid() == b.uid()
        && a.gid() == b.gid()
        && a.nlink() == b.nlink()
}
fn sha(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    original: [u8; 32],
    proposal: [u8; 32],
    gid: u32,
    mode: u32,
}

// A concurrent process spawn can briefly inherit this open file description.
// Releasing the lock explicitly avoids waiting for every duplicate to close.
struct DirectoryLock<'a>(&'a File);

impl<'a> DirectoryLock<'a> {
    fn acquire(directory: &'a File) -> io::Result<Self> {
        if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let error = io::Error::last_os_error();
            return Err(if error.kind() == io::ErrorKind::WouldBlock {
                io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "Another Toolbox hosts operation is active.",
                )
            } else {
                error
            });
        }
        Ok(Self(directory))
    }
}

impl Drop for DirectoryLock<'_> {
    fn drop(&mut self) {
        // The borrowed directory stays open until the guard has been dropped.
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

fn run(etc: &Path, uid: u32, op: Operation) -> io::Result<bool> {
    let lock = dir(etc, uid, false)?;
    let _guard = DirectoryLock::acquire(&lock)?;
    let state = etc.join(STATE);
    let live = etc.join("hosts");
    let (before, meta, live_mount) = read(&live, uid, false)?;
    if live_mount != mount_id(&lock)? {
        return Err(io::Error::other(
            "Mounted /etc/hosts is not managed by Toolbox.",
        ));
    }
    match fs::symlink_metadata(&state) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if op == Operation::Rollback {
                return Ok(false);
            }
            let (proposal, count) = hosts::checked_cleanup(&before)?;
            if count == 0 {
                return Ok(false);
            }
            let work = tempfile::Builder::new()
                .prefix(".steamos-toolbox-hosts-stage-")
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir_in(etc)?;
            let mode = meta.mode() & 0o7777;
            let mut peer = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(work.path().join(PEER))?;
            peer.write_all(proposal.as_bytes())?;
            if peer.metadata()?.gid() != meta.gid()
                && unsafe { libc::fchown(peer.as_raw_fd(), uid, meta.gid()) } != 0
            {
                return Err(io::Error::last_os_error());
            }
            peer.set_permissions(fs::Permissions::from_mode(mode))?;
            peer.sync_all()?;
            let receipt = Receipt {
                original: sha(&before),
                proposal: sha(proposal.as_bytes()),
                gid: meta.gid(),
                mode,
            };
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(work.path().join(RECEIPT))?;
            out.set_permissions(fs::Permissions::from_mode(0o600))?;
            serde_json::to_writer(&mut out, &receipt).map_err(io::Error::other)?;
            out.sync_all()?;
            dir(work.path(), uid, true)?.sync_all()?;
            safe_fs::rename_new(work.path(), &state)?;
            lock.sync_all()?;
        }
        Err(e) => return Err(e),
        Ok(_) => {}
    }
    let saved = dir(&state, uid, true)?;
    let (receipt, _, receipt_mount) = read(&state.join(RECEIPT), uid, true)?;
    let r: Receipt = serde_json::from_slice(&receipt).map_err(io::Error::other)?;
    let peer = state.join(PEER);
    let (other, peer_meta, peer_mount) = read(&peer, uid, false)?;
    if [receipt_mount, peer_mount, mount_id(&saved)?]
        .iter()
        .any(|id| *id != live_mount)
    {
        return Err(unexpected());
    }
    let applied = (sha(&before), sha(&other)) == (r.proposal, r.original);
    let ready = (sha(&before), sha(&other)) == (r.original, r.proposal);
    let (original, proposal) = if applied {
        (&other, &before)
    } else {
        (&before, &other)
    };
    let (verified, count) = hosts::checked_cleanup(original)?;
    if !(applied || ready)
        || r.original == r.proposal
        || count == 0
        || verified.as_bytes() != proposal
        || [&meta, &peer_meta]
            .into_iter()
            .any(|m| m.gid() != r.gid || m.mode() & 0o7777 != r.mode)
    {
        return Err(unexpected());
    }
    if op == Operation::Clean && applied || op == Operation::Rollback && ready {
        return Ok(false);
    }
    if !unchanged(&meta, &fs::symlink_metadata(&live)?)
        || !unchanged(&peer_meta, &fs::symlink_metadata(&peer)?)
    {
        return Err(unexpected());
    }
    safe_fs::rename_exchange(&live, &peer)?;
    // Verify the two inodes and contents after exchange, since an outside
    // privileged editor is not bound by our directory lock.
    let verify = |path: &Path, expected: &[u8], prior: &fs::Metadata| {
        read(path, uid, false).is_ok_and(|(bytes, m, id)| {
            bytes == expected
                && id == live_mount
                && (m.dev(), m.ino(), m.mode(), m.gid())
                    == (prior.dev(), prior.ino(), prior.mode(), prior.gid())
        })
    };
    if !verify(&live, &other, &peer_meta) || !verify(&peer, &before, &meta) {
        if verify(&live, &other, &peer_meta) {
            safe_fs::rename_exchange(&live, &peer)?;
            saved.sync_all()?;
            lock.sync_all()?;
        }
        return Err(io::Error::other(
            "Hosts changed during the operation. Inspect the current file and the private Toolbox hosts state before retrying.",
        ));
    }
    saved.sync_all()?;
    lock.sync_all()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIXTURE: &[u8] = b"127.0.0.1 localhost\r\n192.0.2.1 store.steampowered.com independent.lan # leave\r\n::1 s.team\r\n";
    const CLEANED: &[u8] = b"127.0.0.1 localhost\r\n192.0.2.1 independent.lan # leave\r\n";
    #[test]
    fn directory_lock_ends_with_the_operation_even_with_an_open_duplicate() {
        let temp = tempfile::tempdir().unwrap();
        let first = File::open(temp.path()).unwrap();
        let second = File::open(temp.path()).unwrap();
        let guard = DirectoryLock::acquire(&first).unwrap();
        let duplicate = first.try_clone().unwrap();
        assert!(
            matches!(DirectoryLock::acquire(&second), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
        );
        drop(guard);
        drop(first);
        let _next = DirectoryLock::acquire(&second).unwrap();
        drop(duplicate);
    }

    #[test]
    fn review_is_read_only_and_detects_unrelated_edits_and_rollback_state() {
        let d = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let file = d.path().join("hosts");
        fs::write(&file, FIXTURE).unwrap();
        let before = review_at(d.path(), uid).unwrap();
        assert_eq!(before.aliases, 2);
        assert!(!before.has_transaction);
        assert!(!d.path().join(STATE).exists());
        assert_eq!(fs::read(&file).unwrap(), FIXTURE);
        fs::write(&file, [FIXTURE, b"# a new comment"].concat()).unwrap();
        assert!(review_at(d.path(), uid).unwrap() != before);
        assert!(run(d.path(), uid, Operation::Clean).unwrap());
        let clean = review_at(d.path(), uid).unwrap();
        assert_eq!(clean.aliases, 0);
        assert!(clean.has_transaction);
        assert!(run(d.path(), uid, Operation::Rollback).unwrap());
        assert_eq!(review_at(d.path(), uid).unwrap().aliases, 2);
    }

    #[test]
    fn exchange_is_exact_reversible_and_preserves_mode() {
        let d = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let file = d.path().join("hosts");
        fs::write(&file, FIXTURE).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        let inode = fs::metadata(&file).unwrap().ino();
        assert!(run(d.path(), uid, Operation::Clean).unwrap());
        assert_eq!(fs::read(&file).unwrap(), CLEANED);
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o7777, 0o640);
        assert_eq!(fs::read(d.path().join(STATE).join(PEER)).unwrap(), FIXTURE);
        assert_eq!(
            fs::metadata(d.path().join(STATE)).unwrap().mode() & 0o7777,
            0o700
        );
        assert!(!run(d.path(), uid, Operation::Clean).unwrap());
        fs::write(&file, "new owner edit").unwrap();
        assert!(run(d.path(), uid, Operation::Rollback).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"new owner edit");
        fs::write(&file, CLEANED).unwrap();
        assert!(run(d.path(), uid, Operation::Rollback).unwrap());
        assert!(!run(d.path(), uid, Operation::Rollback).unwrap());
        assert_eq!(fs::read(&file).unwrap(), FIXTURE);
        assert_eq!(fs::metadata(&file).unwrap().ino(), inode);
        assert!(run(d.path(), uid, Operation::Clean).unwrap());
    }

    #[test]
    fn rejects_symlinks_hardlinks_and_linked_state() {
        let d = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let file = d.path().join("hosts");
        let foreign = d.path().join("foreign");
        fs::write(&foreign, FIXTURE).unwrap();
        std::os::unix::fs::symlink(&foreign, &file).unwrap();
        assert!(run(d.path(), uid, Operation::Clean).is_err());
        fs::remove_file(&file).unwrap();
        fs::hard_link(&foreign, &file).unwrap();
        assert!(run(d.path(), uid, Operation::Clean).is_err());
        fs::remove_file(&file).unwrap();
        fs::write(&file, FIXTURE).unwrap();
        std::os::unix::fs::symlink(d.path(), d.path().join(STATE)).unwrap();
        assert!(run(d.path(), uid, Operation::Clean).is_err());
        assert_eq!(fs::read(file).unwrap(), FIXTURE);
        assert_eq!(fs::read(foreign).unwrap(), FIXTURE);
    }
}
