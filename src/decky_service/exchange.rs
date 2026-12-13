//! Stopped-service-only atomic exchange for the user-scoped Decky binary.
use super::*;
use crate::safe_fs;
use std::os::fd::AsRawFd;

const SLOT: &str = "decky-loader-previous";

fn v(tag: &str) -> io::Result<[u32; 3]> {
    let bad = || {
        io::Error::other("Only exact stable vMAJOR.MINOR.PATCH Decky Loader tags are supported.")
    };
    let mut parts = tag.strip_prefix('v').ok_or_else(bad)?.split('.');
    let mut version = [0; 3];
    for n in &mut version {
        let s = parts.next().ok_or_else(bad)?;
        if s.is_empty()
            || !s.bytes().all(|b| b.is_ascii_digit())
            || (s.len() > 1 && s.starts_with('0'))
        {
            return Err(bad());
        }
        *n = s.parse().map_err(|_| bad())?;
    }
    if parts.next().is_some() {
        return Err(bad());
    }
    Ok(version)
}

pub(crate) struct ServiceLock(fs::File);

impl std::ops::Deref for ServiceLock {
    type Target = fs::File;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for ServiceLock {
    fn drop(&mut self) {
        // A concurrent fork can retain the open file description until exec.
        // End the transaction here, even if a duplicate is still open.
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

pub(super) fn lock(paths: &Paths, create: bool) -> io::Result<ServiceLock> {
    let parent = paths
        .data
        .parent()
        .ok_or_else(|| io::Error::other("Missing Decky parent."))?;
    subtree(&paths.home, parent, paths.uid, create)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(parent)?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "Another Toolbox Decky service operation is active.",
        ));
    }
    Ok(ServiceLock(file))
}

fn verified(files: &Path, uid: u32) -> io::Result<Receipt> {
    owned(files, uid, 0o077)?;
    let root = fs::symlink_metadata(files)?;
    if root.permissions().mode() & 0o7777 != 0o700
        || !files
            .parent()
            .is_some_and(|p| fs::metadata(p).is_ok_and(|m| m.dev() == root.dev()))
        || fs::read_dir(files)?.count() != 2
    {
        return Err(io::Error::other(
            "Decky binary directory contains unexpected state.",
        ));
    }
    for (name, mode, cap) in [(FILE, 0o700, MAX_BINARY), (RECEIPT, 0o600, 8192)] {
        let m = fs::symlink_metadata(files.join(name))?;
        if !m.is_file()
            || m.uid() != uid
            || m.nlink() != 1
            || m.dev() != root.dev()
            || m.permissions().mode() & 0o7777 != mode
            || m.len() > cap
        {
            return Err(io::Error::other(
                "Invalid Decky binary or receipt ownership, mode or size.",
            ));
        }
    }
    let metadata = read_file(&files.join(RECEIPT), 8192)?;
    let r: Receipt = serde_json::from_slice(&metadata).map_err(io::Error::other)?;
    v(&r.tag)?;
    let bytes = read_file(&files.join(FILE), MAX_BINARY)?;
    if !is_x86_64_elf(&bytes) || sha(&bytes) != r.digest {
        return Err(io::Error::other(
            "Decky binary does not match its managed receipt.",
        ));
    }
    Ok(r)
}

fn verify_marker(a: &Receipt, b: &Receipt) -> io::Result<()> {
    if a.marker != b.marker {
        return Err(io::Error::other(
            "Loader generations disagree about the native Steam marker.",
        ));
    }
    Ok(())
}

fn swap(
    paths: &Paths,
    parent: &fs::File,
    slot: &Path,
    want: &Receipt,
    before: &Receipt,
    guard: impl Fn() -> io::Result<()>,
) -> io::Result<PathBuf> {
    guard()?;
    if &verified(&paths.data, paths.uid)? != before || &verified(slot, paths.uid)? != want {
        return Err(io::Error::other(
            "Decky files changed before the atomic switch.",
        ));
    }
    safe_fs::rename_exchange(&paths.data, slot)?;
    parent.sync_all()?;
    if verified(&paths.data, paths.uid)? != *want || verified(slot, paths.uid)? != *before {
        return Err(io::Error::other(
            "Could not verify the exchanged generations; both directories were retained.",
        ));
    }
    Ok(paths.data.clone())
}

pub(super) fn update(
    paths: &Paths,
    parent: &fs::File,
    tag: &str,
    digest: &str,
    mut source: impl Read,
    guard: impl Fn() -> io::Result<()>,
) -> io::Result<PathBuf> {
    guard()?;
    let before = verified(&paths.data, paths.uid)?;
    if v(tag)? <= v(&before.tag)? {
        return Err(io::Error::other(
            "The stable Decky release is not newer than the installed version.",
        ));
    }
    let mut bytes = Vec::new();
    (&mut source).take(MAX_BINARY + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BINARY || !is_x86_64_elf(&bytes) || sha(&bytes) != digest {
        return Err(io::Error::other(
            "The new Decky executable failed its architecture or digest check.",
        ));
    }
    let base = paths
        .data
        .parent()
        .ok_or_else(|| io::Error::other("Missing Decky parent."))?;
    let slot = base.join(SLOT);
    let want = Receipt {
        tag: tag.into(),
        digest: digest.into(),
        marker: before.marker.clone(),
    };
    if let Err(e) = fs::symlink_metadata(&slot) {
        if e.kind() != io::ErrorKind::NotFound {
            return Err(e);
        }
    } else {
        let prior = verified(&slot, paths.uid)?;
        verify_marker(&before, &prior)?;
        if prior == want {
            return swap(paths, parent, &slot, &want, &before, guard);
        }
        if v(&prior.tag)? >= v(&before.tag)? {
            return Err(io::Error::other(
                "A different prepared Decky generation already exists; it was not overwritten.",
            ));
        }
        archive_slot(base, parent, &slot, &prior)?;
    }
    let stage = tempfile::Builder::new()
        .prefix(".decky-loader-stage-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(base)?;
    write_new(&stage.path().join(FILE), bytes.as_slice(), 0o700)?;
    write_new(
        &stage.path().join(RECEIPT),
        serde_json::to_vec(&want)
            .map_err(io::Error::other)?
            .as_slice(),
        0o600,
    )?;
    fs::File::open(stage.path())?.sync_all()?;
    safe_fs::rename_new(stage.path(), &slot)?;
    parent.sync_all()?;
    swap(paths, parent, &slot, &want, &before, guard)
}

fn archive_slot(base: &Path, parent: &fs::File, slot: &Path, receipt: &Receipt) -> io::Result<()> {
    let id = sha(&serde_json::to_vec(receipt).map_err(io::Error::other)?);
    safe_fs::rename_new(slot, &base.join(format!("decky-loader-history-{id}")))?;
    parent.sync_all()
}

pub(super) fn retain_for_removal(paths: &Paths, parent: &fs::File) -> io::Result<()> {
    let base = paths
        .data
        .parent()
        .ok_or_else(|| io::Error::other("Missing Decky parent."))?;
    let slot = base.join(SLOT);
    match fs::symlink_metadata(&slot) {
        Ok(_) => {
            let prior = verified(&slot, paths.uid)?;
            verify_marker(&paths.receipt()?, &prior)?;
            archive_slot(base, parent, &slot, &prior)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub(super) fn rollback(
    paths: &Paths,
    parent: &fs::File,
    guard: impl Fn() -> io::Result<()>,
) -> io::Result<PathBuf> {
    guard()?;
    let current = verified(&paths.data, paths.uid)?;
    let slot = paths
        .data
        .parent()
        .ok_or_else(|| io::Error::other("Missing Decky parent."))?
        .join(SLOT);
    let previous = verified(&slot, paths.uid)?;
    verify_marker(&current, &previous)?;
    if v(&previous.tag)? >= v(&current.tag)? {
        return Err(io::Error::other(
            "The retained generation is not an earlier Decky release.",
        ));
    }
    swap(paths, parent, &slot, &previous, &current, guard)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binary(last: u8) -> Vec<u8> {
        let mut x = vec![0; 64];
        x[..6].copy_from_slice(b"\x7fELF\x02\x01");
        x[18] = 0x3e;
        x[63] = last;
        x
    }

    #[test]
    fn transaction_releases_lock_even_with_a_duplicate_descriptor() {
        let tmp = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let paths = Paths::new(tmp.path(), &tmp.path().join(".config"), uid).unwrap();
        let guard = lock(&paths, true).unwrap();
        let duplicate = guard.try_clone().unwrap();
        assert!(lock(&paths, false).is_err());
        drop(guard);
        let _next = lock(&paths, false).unwrap();
        drop(duplicate);
        assert!(lock(&paths, false).is_err());
    }

    #[test]
    fn swaps_only_loader_and_receipt_then_recovers_previous_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let paths = Paths::new(tmp.path(), &tmp.path().join(".config"), uid).unwrap();
        let file = lock(&paths, true).unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&paths.data)
            .unwrap();
        let original = binary(1);
        let next = binary(2);
        write_new(&paths.data.join(FILE), original.as_slice(), 0o700).unwrap();
        let receipt = Receipt {
            tag: "v3.1.0".into(),
            digest: sha(&original),
            marker: None,
        };
        write_new(
            &paths.data.join(RECEIPT),
            serde_json::to_vec(&receipt).unwrap().as_slice(),
            0o600,
        )
        .unwrap();
        let plugins = tmp.path().join("plugins");
        fs::write(&plugins, b"leave untouched").unwrap();
        assert!(
            update(
                &paths,
                &file,
                "v3.0.0",
                &sha(&next),
                next.as_slice(),
                || Ok(())
            )
            .is_err()
        );
        assert!(
            update(
                &paths,
                &file,
                "v3.1.1",
                &sha(&original),
                next.as_slice(),
                || Ok(())
            )
            .is_err()
        );
        assert!(
            update(
                &paths,
                &file,
                "v3.1.1",
                &sha(&next),
                next.as_slice(),
                || Err(io::Error::other("active"))
            )
            .is_err()
        );
        update(
            &paths,
            &file,
            "v3.1.1",
            &sha(&next),
            next.as_slice(),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read(paths.data.join(FILE)).unwrap(), next);
        rollback(&paths, &file, || Ok(())).unwrap();
        assert_eq!(fs::read(paths.data.join(FILE)).unwrap(), original);
        assert!(rollback(&paths, &file, || Ok(())).is_err());
        assert_eq!(fs::read(plugins).unwrap(), b"leave untouched");
    }
}
