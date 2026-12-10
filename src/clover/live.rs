//! Explicit single-file Clover settings apply and rollback. No privilege escalation.
use super::{KEY_FILES, STANDARD, accepted_mount, child, drafts, file, private, snapshot};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::{
    ffi::CString,
    fs::{self, File},
    io::{self, Write},
    os::{fd::AsRawFd, unix::ffi::OsStrExt},
    path::{Path, PathBuf},
};

const RECEIPT: &str = "apply-receipt-v1.json";
const CAP: u64 = KEY_FILES[1].1;

#[derive(Clone, Debug)]
pub struct Change {
    mount: &'static str,
    id: String,
    rollback: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Checks {
    original_sha512: String,
    draft_sha512: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Receipt {
    mount: String,
    mount_id: u64,
    boot_id: String,
    original_sha512: String,
    draft_sha512: String,
}

fn invalid() -> io::Error {
    io::Error::other("Invalid Clover settings draft, mount, or receipt.")
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha512::digest(bytes))
}

fn get(folder: &File, basename: &str, cap: u64) -> io::Result<Vec<u8>> {
    snapshot::bounded(folder, basename.as_ref(), cap)
}

fn mount_id(dir: &File) -> io::Result<u64> {
    fs::read_to_string(format!("/proc/self/fdinfo/{}", dir.as_raw_fd()))?
        .lines()
        .find_map(|s| {
            s.strip_prefix("mnt_id:")
                .and_then(|val| val.trim().parse().ok())
        })
        .ok_or_else(invalid)
}

fn require_bytes(dir: &File, name: &str, expected: &[u8]) -> io::Result<()> {
    if get(dir, name, CAP)? != expected {
        return Err(io::Error::other(
            "The live Clover file differs from the expected version; nothing was overwritten.",
        ));
    }
    Ok(())
}

pub(super) fn install(dir: &File, name: &str, expected: &[u8], desired: &[u8]) -> io::Result<()> {
    require_bytes(dir, name, expected)?;
    let pinned = snapshot::fd_path(dir);
    let mut temp = tempfile::Builder::new()
        .prefix(".toolbox-clover-")
        .suffix(".tmp")
        .tempfile_in(&pinned)?;
    temp.write_all(desired)?;
    temp.as_file().sync_all()?;
    // Recheck after staging and use exchange: the displaced file remains available.
    require_bytes(dir, name, expected)?;
    let current = pinned.join(name);
    crate::safe_fs::rename_exchange(temp.path(), &current)?;
    let staged_name = temp
        .path()
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(invalid)?;
    let old_ok = get(dir, staged_name, CAP).is_ok_and(|v| v == expected);
    let new_ok = get(dir, name, CAP).is_ok_and(|v| v == desired);
    if !old_ok || !new_ok {
        if new_ok && crate::safe_fs::rename_exchange(temp.path(), &current).is_ok() {
            dir.sync_all()?;
            return Err(io::Error::other(
                "A concurrent edit was detected and restored.",
            ));
        }
        let staging_name = staged_name.to_owned();
        let _ = temp.keep();
        return Err(io::Error::other(format!(
            "Concurrent change; inspect Clover and the retained {staging_name} recovery file."
        )));
    }
    if let Err(error) = dir.sync_all() {
        let staging_name = staged_name.to_owned();
        let _ = temp.keep();
        return Err(io::Error::other(format!(
            "Could not sync EFI; inspect Clover and retained {staging_name}: {error}"
        )));
    }
    temp.close()?;
    dir.sync_all()?;
    Ok(())
}

/// Read-only availability hint. The execution path still reopens and rechecks everything.
pub(super) fn appears_writable(mount: &'static str) -> bool {
    fn probe(mount: &'static str) -> io::Result<bool> {
        let mount = accepted_mount(&fs::read_to_string(super::MOUNTINFO)?, mount)?;
        let mount = snapshot::open_dir(&mount)?;
        snapshot::confirm_vfat(&mount)?;
        let clover = snapshot::named_dir(&snapshot::named_dir(&mount, "EFI")?, "CLOVER")?;
        let directory = snapshot::fd_path(&clover);
        let active = child(&directory, KEY_FILES[1].0)?;
        if !fs::symlink_metadata(&active)?.is_file() {
            return Ok(false);
        }
        let path = CString::new(directory.as_os_str().as_bytes())?;
        Ok(unsafe {
            libc::faccessat(
                libc::AT_FDCWD,
                path.as_ptr(),
                libc::W_OK | libc::X_OK,
                libc::AT_EACCESS,
            )
        } == 0)
    }
    probe(mount).unwrap_or(false)
}

impl Change {
    pub(super) fn parse(target: &str, rollback: bool) -> Result<Self, &'static str> {
        let (mount, id) = target
            .split_once('|')
            .ok_or("Use MOUNT|clover-settings-DRAFT.")?;
        let mount = STANDARD
            .into_iter()
            .find(|p| *p == mount)
            .ok_or("Use a standard VFAT mount.")?;
        let suffix = id
            .strip_prefix("clover-settings-")
            .ok_or("Use the draft folder name.")?;
        if !(5..=24).contains(&suffix.len()) || !suffix.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err("Use the draft folder name, not a path.");
        }
        Ok(Self {
            mount,
            id: id.into(),
            rollback,
        })
    }

    pub(super) fn describe(&self, en: bool) -> String {
        match (self.rollback, en) {
            (false, true) => format!(
                "Apply verified draft {} to the existing Clover config at {}. Requires an already writable VFAT mount and exact original content. Does not alter firmware order.",
                self.id, self.mount
            ),
            (true, true) => format!(
                "Restore only the original Clover config for {} on the same VFAT mount this boot. Reject if the active config has changed.",
                self.id
            ),
            (false, false) => format!(
                "把已校验的草稿 {} 应用到 {}。要求 EFI 已可写，且原配置未变。不改启动顺序。",
                self.id, self.mount
            ),
            (true, false) => format!(
                "在本次启动的同一挂载点恢复 {} 的原始配置。配置已变更则拒绝恢复。",
                self.id
            ),
        }
    }

    pub(super) fn run(&self, home: &Path, uid: u32) -> io::Result<PathBuf> {
        let root = drafts(home, uid)?;
        let lock = snapshot::open_dir(&root)?;
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let folder = root.join(&self.id);
        private(&folder, uid, 0o077)?;
        let pinned = snapshot::open_dir(&folder)?;
        let checks: Checks = serde_json::from_slice(&get(&pinned, "checks.json", 4096)?)
            .map_err(io::Error::other)?;
        let original = get(&pinned, "original-config.plist", CAP)?;
        let desired = get(&pinned, "config.plist", CAP)?;
        if digest(&original) != checks.original_sha512
            || digest(&desired) != checks.draft_sha512
            || original == desired
        {
            return Err(invalid());
        }
        let mount = accepted_mount(&fs::read_to_string(super::MOUNTINFO)?, self.mount)?;
        let mount = snapshot::open_dir(&mount)?;
        snapshot::confirm_vfat(&mount)?;
        let clover = snapshot::named_dir(&snapshot::named_dir(&mount, "EFI")?, "CLOVER")?;
        let path = child(&snapshot::fd_path(&clover), KEY_FILES[1].0)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(invalid)?;
        let binding = Receipt {
            mount: self.mount.to_owned(),
            mount_id: mount_id(&mount)?,
            boot_id: fs::read_to_string("/proc/sys/kernel/random/boot_id")?
                .trim()
                .to_owned(),
            original_sha512: checks.original_sha512,
            draft_sha512: checks.draft_sha512,
        };
        if self.rollback {
            let receipt: Receipt =
                serde_json::from_slice(&get(&pinned, RECEIPT, 4096)?).map_err(io::Error::other)?;
            if receipt != binding {
                return Err(invalid());
            }
            install(&clover, name, &desired, &original)?;
        } else {
            require_bytes(&clover, name, &original)?;
            // Persist the checked rollback binding before touching EFI. If the attempt failed
            // before writing, this exact receipt can be reused but never on another mount.
            let serialized = serde_json::to_vec(&binding).map_err(io::Error::other)?;
            match get(&pinned, RECEIPT, 4096) {
                Ok(bytes) if bytes == serialized => {}
                Ok(_) => return Err(invalid()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    file(&snapshot::fd_path(&pinned), RECEIPT, &serialized)?;
                    pinned.sync_all()?;
                }
                Err(e) => return Err(e),
            }
            install(&clover, name, &original, &desired)?;
        }
        Ok(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_exchange_rolls_back_only_its_own_bytes() {
        let disposable = tempfile::tempdir().unwrap();
        let handle = snapshot::open_dir(disposable.path()).unwrap();
        let config = disposable.path().join("config.plist");
        fs::write(&config, b"one").unwrap();
        assert!(install(&handle, "config.plist", b"wrong", b"two").is_err());
        install(&handle, "config.plist", b"one", b"two").unwrap();
        assert_eq!(fs::read(&config).unwrap(), b"two");
        fs::write(&config, b"third").unwrap();
        assert!(install(&handle, "config.plist", b"two", b"one").is_err());
        assert_eq!(fs::read(&config).unwrap(), b"third");
        fs::write(&config, b"two").unwrap();
        install(&handle, "config.plist", b"two", b"one").unwrap();
        assert_eq!(fs::read(&config).unwrap(), b"one");
        assert_eq!(fs::read_dir(disposable.path()).unwrap().count(), 1);
    }
}
