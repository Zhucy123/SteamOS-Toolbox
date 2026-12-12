//! User-only offline signed releases. No administration or networking.
use super::{
    Contents, DESKTOP, MANIFEST_LIMIT, MAX_ARCHIVE, SignedRelease, Verified, hex, inspect_archive,
    invalid, open_selected, parse, pin_path, private_directory, regular, require_upgrade, small,
    verify_inner,
};
use crate::safe_fs::rename_new;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

const RECEIPT: &str = "managed-release-v1.json";
const MANIFEST: &str = "manifest";
const SIGNATURE: &str = "signature";
const RECEIPT_LIMIT: u64 = 512;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    active: String,
    previous: Option<String>,
}

pub struct Status {
    pub active: Verified,
    pub previous: Option<Verified>,
}

struct Store {
    root: File,
    path: PathBuf,
}

impl Store {
    fn open(path: &Path, write: bool) -> io::Result<Self> {
        let root = private_directory(path)?;
        let flag = if write { libc::LOCK_EX } else { libc::LOCK_SH };
        if unsafe { libc::flock(root.as_raw_fd(), flag | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let path = pin_path(&root);
        Ok(Self { root, path })
    }

    fn receipt(&self) -> io::Result<Option<Receipt>> {
        let path = self.path.join(RECEIPT);
        let file = match regular(&path, RECEIPT_LIMIT) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        check_file(&file, 0o600)?;
        let mut data = Vec::new();
        file.take(RECEIPT_LIMIT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > RECEIPT_LIMIT {
            return Err(invalid("Managed release receipt is too large."));
        }
        let receipt: Receipt = serde_json::from_slice(&data)
            .map_err(|_| invalid("Malformed managed release receipt."))?;
        if hex::<32>(&receipt.active).is_none()
            || receipt
                .previous
                .as_ref()
                .is_some_and(|id| hex::<32>(id).is_none() || id == &receipt.active)
            || data != encode(&receipt)?
        {
            return Err(invalid("Malformed managed release receipt."));
        }
        Ok(Some(receipt))
    }

    fn release(&self, id: &str, key: &str) -> io::Result<Verified> {
        self.open_release(id, key).map(|(result, _)| result)
    }

    fn open_release(&self, id: &str, key: &str) -> io::Result<(Verified, File)> {
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(self.path.join(format!("release-{id}")))?;
        let meta = dir.metadata()?;
        if meta.uid() != uid() || meta.mode() & 0o7777 != 0o700 {
            return Err(invalid("Managed release directory is not private."));
        }
        let path = pin_path(&dir);
        let manifest = path.join(MANIFEST);
        let signature = path.join(SIGNATURE);
        let bytes = small(&manifest, MANIFEST_LIMIT)?;
        if format!("{:x}", Sha256::digest(&bytes)) != id {
            return Err(invalid("Stored release does not match its receipt digest."));
        }
        let archive = path.join(parse(&bytes)?.name);
        for (file, limit) in [
            (&manifest, MANIFEST_LIMIT),
            (&signature, 64),
            (&archive, MAX_ARCHIVE),
        ] {
            check_file(&regular(file, limit)?, 0o400)?;
        }
        let scratch = tempfile::tempdir()?;
        let mut snapshot = tempfile::tempfile()?;
        let result = verify_inner(&archive, &manifest, &signature, key, Some(&mut snapshot))?;
        if result.manifest_sha256 != id {
            return Err(invalid(
                "Authenticated release does not match its receipt digest.",
            ));
        }
        snapshot.rewind()?;
        inspect_archive(
            snapshot,
            &result.version,
            Some((scratch.path(), Contents::Desktop)),
        )?;
        let program = open_selected(&scratch.path().join(DESKTOP), &path.join(DESKTOP))?;
        Ok((result, program))
    }

    fn status(&self, receipt: &Receipt, key: &str) -> io::Result<Status> {
        let active = self.release(&receipt.active, key)?;
        let previous = receipt
            .previous
            .as_deref()
            .map(|id| self.release(id, key))
            .transpose()?;
        if let Some(previous) = &previous {
            require_upgrade(&previous.version, &active.version)?;
        }
        Ok(Status { active, previous })
    }

    fn activate(&self, receipt: &Receipt, first: bool) -> io::Result<()> {
        let mut next = tempfile::NamedTempFile::new_in(&self.path)?;
        check_file(next.as_file(), 0o600)?;
        next.write_all(&encode(receipt)?)?;
        next.as_file().sync_all()?;
        let target = self.path.join(RECEIPT);
        if first {
            rename_new(next.path(), &target)?;
        } else {
            fs::rename(next.path(), &target)?;
        }
        let _ = next.keep();
        self.root.sync_all().map_err(|e| io::Error::other(format!(
            "Receipt was switched, but its durability could not be confirmed; check managed status: {e}"
        )))
    }
}

fn encode(receipt: &Receipt) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec(receipt)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn check_file(file: &File, mode: u32) -> io::Result<()> {
    let m = file.metadata()?;
    if m.uid() != uid() || m.mode() & 0o7777 != mode || m.nlink() != 1 {
        return Err(invalid(
            "Managed release file has unexpected owner, permissions or links.",
        ));
    }
    Ok(())
}

fn new_file(path: PathBuf) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o400)
        .open(path)
}

fn stage(
    input: SignedRelease<'_>,
    key: &str,
    store: &Store,
    apply: bool,
) -> io::Result<(tempfile::TempDir, Verified)> {
    let mut builder = tempfile::Builder::new();
    builder.permissions(fs::Permissions::from_mode(0o700));
    let dir = if apply {
        builder.tempdir_in(&store.path)?
    } else {
        builder.tempdir()?
    };
    let bytes = small(input.manifest, MANIFEST_LIMIT)?;
    let name = parse(&bytes)?.name;
    if input.archive.file_name().and_then(|n| n.to_str()) != Some(name) {
        return Err(invalid("Archive name does not match the signed manifest."));
    }
    let manifest = dir.path().join(MANIFEST);
    let sig = dir.path().join(SIGNATURE);
    for (path, data) in [
        (&manifest, bytes.as_slice()),
        (&sig, &small(input.signature, 64)?),
    ] {
        let mut file = new_file(path.clone())?;
        file.write_all(data)?;
        file.sync_all()?;
    }
    let archive = dir.path().join(name);
    let mut snapshot = new_file(archive.clone())?;
    let result = verify_inner(input.archive, &manifest, &sig, key, Some(&mut snapshot))?;
    snapshot.sync_all()?;
    // Validate the entire stream. Extract the desktop binary only.
    inspect_archive(
        regular(&archive, MAX_ARCHIVE)?,
        &result.version,
        Some((dir.path(), Contents::Desktop)),
    )?;
    File::open(dir.path())?.sync_all()?;
    Ok((dir, result))
}

/// Execute the verified desktop through the same opened file, never by
/// looking up its release path again. No helper is selected or invoked.
pub fn launch(directory: &Path, key: &str, version_only: bool) -> io::Result<()> {
    use std::{os::unix::process::CommandExt, process::Command};
    if unsafe { libc::getuid() != libc::geteuid() || libc::getgid() != libc::getegid() } {
        return Err(invalid(
            "Managed launch does not accept elevated identities.",
        ));
    }
    let store = Store::open(directory, false)?;
    let current = store
        .receipt()?
        .ok_or_else(|| invalid("Managed release not initialized."))?;
    let (active, program) = store.open_release(&current.active, key)?;
    if let Some(previous) = current.previous {
        let previous = store.release(&previous, key)?;
        require_upgrade(&previous.version, &active.version)?;
    }
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1_u64, 0_u64, 0_u64, 0_u64) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // For the ELF binary, Linux resolves this descriptor while exec is
    // entering the process image; it closes the descriptor on success.
    let mut command = Command::new(pin_path(&program));
    command.arg0(DESKTOP);
    if version_only {
        command.arg("--version");
    }
    let error = command.exec();
    drop(program);
    drop(store);
    Err(error)
}

/// Read the cache against the signed current receipt. Never rely on a
/// caller-supplied baseline or create anything inside the store or cache.
pub fn check_cached_update(
    directory: &Path,
    cache: &Path,
    key: &str,
) -> io::Result<Option<Verified>> {
    if directory == cache {
        return Err(invalid("Use a separate directory for the release cache."));
    }
    let store = Store::open(directory, false)?;
    let current = store
        .receipt()?
        .ok_or_else(|| invalid("Managed release not initialized."))?;
    let active = store.status(&current, key)?.active;
    super::scan_release_cache(cache, &active.version, key)
}

pub fn status(directory: &Path, key: &str) -> io::Result<Status> {
    let store = Store::open(directory, false)?;
    let current = store
        .receipt()?
        .ok_or_else(|| invalid("Managed release not initialized."))?;
    store.status(&current, key)
}

/// Write a signed version and its metadata together, then commit exactly one
/// receipt. A process stopped before activation leaves the old receipt valid.
pub fn install(
    directory: &Path,
    input: SignedRelease<'_>,
    key: &str,
    initialize: bool,
    apply: bool,
) -> io::Result<Verified> {
    install_inner(directory, input, key, initialize, apply, || Ok(()))
}

fn install_inner(
    directory: &Path,
    input: SignedRelease<'_>,
    key: &str,
    initialize: bool,
    apply: bool,
    before_activation: impl FnOnce() -> io::Result<()>,
) -> io::Result<Verified> {
    let store = Store::open(directory, apply)?;
    let current = store.receipt()?;
    if initialize != current.is_none() {
        return Err(invalid(
            "Use init only on an uninitialized managed store; use upgrade otherwise.",
        ));
    }
    let baseline = current.as_ref().map(|r| store.status(r, key)).transpose()?;
    let (staged, result) = stage(input, key, &store, apply)?;
    if let Some(baseline) = baseline {
        require_upgrade(&baseline.active.version, &result.version)?;
    }
    if apply {
        let id = result.manifest_sha256.clone();
        let dest = store.path.join(format!("release-{id}"));
        match rename_new(staged.path(), &dest) {
            Ok(()) => {
                let _ = staged.keep();
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                // A previously interrupted transaction can leave the exact
                // version here. Only resume if every stored byte verifies.
                store.release(&id, key)?;
            }
            Err(e) => return Err(e),
        }
        store.root.sync_all()?;
        before_activation()?;
        store.activate(
            &Receipt {
                active: id,
                previous: current.map(|r| r.active),
            },
            initialize,
        )?;
    }
    Ok(result)
}

pub fn rollback(directory: &Path, key: &str, apply: bool) -> io::Result<Verified> {
    let store = Store::open(directory, apply)?;
    let current = store
        .receipt()?
        .ok_or_else(|| invalid("Managed release not initialized."))?;
    let release = store
        .status(&current, key)?
        .previous
        .ok_or_else(|| invalid("No previous release is recorded."))?;
    if apply {
        let previous = current
            .previous
            .ok_or_else(|| invalid("No previous release is recorded."))?;
        store.activate(
            &Receipt {
                active: previous,
                previous: None,
            },
            false,
        )?;
    }
    Ok(release)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::os::unix::fs::symlink;

    struct Bundle(PathBuf, PathBuf, PathBuf);
    impl Bundle {
        fn input(&self) -> SignedRelease<'_> {
            SignedRelease {
                archive: &self.0,
                manifest: &self.1,
                signature: &self.2,
            }
        }
    }

    fn make_bundle(parent: &Path, version: &str, key: &Ed25519KeyPair) -> Bundle {
        let root = format!("steamos-toolbox-{version}-linux-x86_64");
        let bundle = parent.join(&root);
        fs::create_dir(&bundle).unwrap();
        let archive = bundle.join(format!("{root}.tar.gz"));
        let gz = flate2::write::GzEncoder::new(
            File::create(&archive).unwrap(),
            flate2::Compression::fast(),
        );
        let mut tar = tar::Builder::new(gz);
        let mut head = tar::Header::new_ustar();
        head.set_entry_type(tar::EntryType::Directory);
        head.set_size(0);
        tar.append_data(&mut head, &root, io::empty()).unwrap();
        for name in [DESKTOP, "steamos-toolbox-admin"] {
            let mut payload = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\0\0\x3e\0".to_vec();
            payload.extend_from_slice(format!("{version}:{name}").as_bytes());
            let mut head = tar::Header::new_ustar();
            head.set_size(payload.len() as u64);
            tar.append_data(&mut head, format!("{root}/{name}"), payload.as_slice())
                .unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
        let manifest = bundle.join("manifest");
        let signature = bundle.join("signature");
        let data = super::super::prepare_manifest(&archive).unwrap();
        fs::write(&manifest, &data).unwrap();
        fs::write(&signature, key.sign(&data).as_ref()).unwrap();
        Bundle(archive, manifest, signature)
    }

    #[test]
    fn signed_managed_store_commits_and_rolls_back_one_receipt() {
        assert_ne!(uid(), 0, "Run the private store test as an ordinary user");
        let root = tempfile::tempdir().unwrap();
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(root.path())
            .unwrap();
        let store = dir.path().canonicalize().unwrap();
        let key = Ed25519KeyPair::from_seed_unchecked(&[91; 32]).unwrap();
        let public: String = key
            .public_key()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let a = make_bundle(root.path(), "0.2.0-beta.1", &key);
        let b = make_bundle(root.path(), "0.2.0-beta.2", &key);
        let c = make_bundle(root.path(), "0.2.0", &key);
        let beta = make_bundle(root.path(), "0.3.0-beta.1", &key);
        let receipt = store.join(RECEIPT);

        install(&store, a.input(), &public, true, false).unwrap();
        assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
        install(&store, a.input(), &public, true, true).unwrap();
        let original = fs::read(&receipt).unwrap();
        assert!(
            install_inner(&store, b.input(), &public, false, true, || {
                Err(io::Error::other("interrupted before activation"))
            })
            .is_err()
        );
        assert_eq!(fs::read(&receipt).unwrap(), original);
        assert_eq!(
            status(&store, &public).unwrap().active.version,
            "0.2.0-beta.1"
        );
        let proof = fs::read(&b.2).unwrap();
        fs::write(&b.2, vec![0; 64]).unwrap();
        assert!(install(&store, b.input(), &public, false, true).is_err());
        assert_eq!(fs::read(&receipt).unwrap(), original);
        fs::write(&b.2, proof).unwrap();
        install(&store, b.input(), &public, false, true).unwrap();
        let with_b = fs::read(&receipt).unwrap();
        assert_eq!(
            status(&store, &public).unwrap().active.version,
            "0.2.0-beta.2"
        );
        install(&store, c.input(), &public, false, true).unwrap();
        let with_c = fs::read(&receipt).unwrap();
        let committed: Receipt = serde_json::from_slice(&with_c).unwrap();
        assert!(install(&store, beta.input(), &public, false, true).is_err());
        assert_eq!(fs::read(&receipt).unwrap(), with_c);
        let c_dir = store.join(format!("release-{}", committed.active));
        assert!(!c_dir.join("steamos-toolbox-admin").exists());
        let desktop = c_dir.join(DESKTOP);
        fs::set_permissions(&desktop, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(status(&store, &public).is_err());
        fs::set_permissions(&desktop, fs::Permissions::from_mode(0o500)).unwrap();
        fs::write(
            &receipt,
            encode(&Receipt {
                active: "0".repeat(64),
                previous: committed.previous,
            })
            .unwrap(),
        )
        .unwrap();
        assert!(rollback(&store, &public, true).is_err());
        fs::write(&receipt, &with_c).unwrap();
        assert_eq!(
            rollback(&store, &public, false).unwrap().version,
            "0.2.0-beta.2"
        );
        assert_eq!(fs::read(&receipt).unwrap(), with_c);
        assert_eq!(
            rollback(&store, &public, true).unwrap().version,
            "0.2.0-beta.2"
        );
        let rolled = status(&store, &public).unwrap();
        assert_eq!(rolled.active.version, "0.2.0-beta.2");
        assert!(rolled.previous.is_none());
        assert_ne!(fs::read(&receipt).unwrap(), with_b);
        assert!(rollback(&store, &public, true).is_err());

        let linked = store.join("linked-receipt");
        fs::rename(&receipt, &linked).unwrap();
        symlink(linked, &receipt).unwrap();
        assert!(status(&store, &public).is_err());
    }
}
