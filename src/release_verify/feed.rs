//! Assemble the exact three files an HTTPS update directory would serve.
//! Also install a complete, separately versioned user copy from an offline feed.
use super::{
    MANIFEST_LIMIT, SignedRelease, Verified, inspect_archive, invalid, network, parse, pin_path,
    private_directory, regular, small, verify_inner, verify_manifest_signature,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

/// Install only the exact layout produced by the x86_64 release packager.
/// Never start a program, grant privileges or replace an existing installation.
pub fn install(
    source: &Path,
    public_key: &str,
    destination: &Path,
    apply: bool,
) -> io::Result<Verified> {
    use std::{io::Seek, os::unix::fs::PermissionsExt};
    if unsafe { libc::getuid() != libc::geteuid() || libc::getgid() != libc::getegid() } {
        return Err(invalid(
            "Use a non-elevated identity for user installation.",
        ));
    }
    let source_dir = private_directory(source)?;
    let root = pin_path(&source_dir);
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("Missing installation parent."))?;
    let name = destination
        .file_name()
        .filter(|name| parent.join(name).as_os_str() == destination.as_os_str())
        .ok_or_else(|| invalid("Specify a new installation directory."))?;
    let parent_dir = private_directory(parent)?;
    let pinned = pin_path(&parent_dir);
    let dest = pinned.join(name);
    if destination.starts_with(source) {
        return Err(invalid("Keep the feed separate from the installation."));
    }
    match fs::symlink_metadata(&dest) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
        Ok(_) => return Err(invalid("Installation destination already exists.")),
    }
    let manifest = small(&root.join(network::MANIFEST), MANIFEST_LIMIT)?;
    let signature = small(&root.join(network::SIGNATURE), 64)?;
    verify_manifest_signature(&manifest, &signature, public_key)?;
    let archive = root.join(parse(&manifest)?.name);
    let mut snapshot = tempfile::tempfile()?;
    let verified = super::verify_bytes(
        &archive,
        &manifest,
        &signature,
        public_key,
        Some(&mut snapshot),
    )?;
    snapshot.rewind()?;
    let mut builder = tempfile::Builder::new();
    builder
        .prefix(".toolbox-install-")
        .permissions(fs::Permissions::from_mode(0o700));
    let scratch = if apply {
        builder.tempdir_in(&pinned)?
    } else {
        builder.tempdir()?
    };
    inspect_archive(
        snapshot,
        &verified.version,
        Some((scratch.path(), super::Contents::Full)),
    )?;
    if apply {
        File::open(scratch.path())?.sync_all()?;
        crate::safe_fs::rename_new(scratch.path(), &dest)?;
        let _ = scratch.keep();
        parent_dir.sync_all().map_err(|e| io::Error::other(format!(
            "Installation published, but its parent could not be synced. Check {} before retrying: {e}",
            destination.display()
        )))?;
    }
    Ok(verified)
}

pub fn stage(
    release: SignedRelease<'_>,
    public_key: &str,
    destination: &Path,
    apply: bool,
) -> io::Result<Verified> {
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("Specify a new release feed directory within a private parent."))?;
    let name = destination
        .file_name()
        .filter(|name| parent.join(name) == destination)
        .ok_or_else(|| invalid("Specify a new release feed directory by its absolute path."))?;
    let parent_file = private_directory(parent)?;
    let pinned = pin_path(&parent_file);
    let dest = pinned.join(name);
    match fs::symlink_metadata(&dest) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
        Ok(_) => {
            return Err(invalid(
                "The destination already exists; nothing was overwritten.",
            ));
        }
    }

    let manifest_bytes = small(release.manifest, MANIFEST_LIMIT)?;
    let signature_bytes = small(release.signature, 64)?;
    verify_manifest_signature(&manifest_bytes, &signature_bytes, public_key)?;
    let advertised = parse(&manifest_bytes)?;
    if release.archive.file_name().and_then(|n| n.to_str()) != Some(advertised.name) {
        return Err(invalid("Archive name does not match the signed manifest."));
    }

    // Copy exactly one bounded archive and the authenticated metadata bytes
    // into a new private directory. Run every check on the staged copy.
    let scratch = tempfile::Builder::new()
        .prefix(".toolbox-release-feed-")
        .tempdir_in(&pinned)?;
    let archive = scratch.path().join(advertised.name);
    let manifest = scratch.path().join(network::MANIFEST);
    let signature = scratch.path().join(network::SIGNATURE);
    store(&manifest, &manifest_bytes)?;
    store(&signature, &signature_bytes)?;
    let mut input = regular(release.archive, advertised.bytes)?.take(advertised.bytes + 1);
    let mut copy = new_file(&archive)?;
    if io::copy(&mut input, &mut copy)? != advertised.bytes {
        return Err(invalid(
            "The staged archive length changed while reading it.",
        ));
    }
    copy.sync_all()?;
    drop(copy);

    let verified = verify_inner(&archive, &manifest, &signature, public_key, None)?;
    inspect_archive(
        regular(&archive, advertised.bytes)?,
        &verified.version,
        None,
    )?;
    if apply {
        File::open(scratch.path())?.sync_all()?;
        crate::safe_fs::rename_new(scratch.path(), &dest)?;
        let _keep_dir = scratch.keep();
        parent_file.sync_all().map_err(|e| {
            io::Error::other(format!(
                "The feed was staged at {}, but syncing its parent failed: {e}. Check the local copy before use.",
                destination.display()
            ))
        })?;
    }
    Ok(verified)
}

fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o400)
        .open(path)
}

fn store(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut output = new_file(path)?;
    output.write_all(bytes)?;
    output.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release_verify::{DOMAIN, TARGET, prepare_manifest};
    use flate2::{Compression, write::GzEncoder};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn stage_feed_only_publishes_verified_exact_bytes_and_refuses_overwrite() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path().canonicalize().unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let output = dir.join("immutable");
        let archive = dir.join("steamos-toolbox-0.2.0-beta.101-linux-x86_64.tar.gz");
        let manifest = dir.join("source.manifest");
        let signature = dir.join("source.signature");
        let keypair = Ed25519KeyPair::from_seed_unchecked(&[17; 32]).unwrap();
        let key = keypair
            .public_key()
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let create_manifest = |bytes: &[u8]| {
            fs::write(&manifest, bytes).unwrap();
            fs::write(&signature, keypair.sign(bytes).as_ref()).unwrap();
        };
        let input = |apply| {
            stage(
                SignedRelease {
                    archive: &archive,
                    manifest: &manifest,
                    signature: &signature,
                },
                &key,
                &output,
                apply,
            )
        };
        let nonsense = b"valid signed bytes, invalid release layout";
        fs::write(&archive, nonsense).unwrap();
        create_manifest(format!("{DOMAIN}\ntarget={TARGET}\nversion=0.2.0-beta.101\narchive={}\nsize={}\nsha256={:x}\n", archive.file_name().unwrap().to_str().unwrap(), nonsense.len(), Sha256::digest(nonsense)).as_bytes());
        assert!(input(true).is_err());
        assert!(!output.exists());

        let root = "steamos-toolbox-0.2.0-beta.101-linux-x86_64";
        let gzip = GzEncoder::new(File::create(&archive).unwrap(), Compression::fast());
        let mut tarball = tar::Builder::new(gzip);
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_mode(0o755);
        header.set_size(0);
        tarball.append_data(&mut header, root, io::empty()).unwrap();
        let fake_elf = [
            0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x3e, 0,
        ];
        for program in ["steamos-toolbox", "steamos-toolbox-admin"] {
            let mut h = tar::Header::new_ustar();
            h.set_mode(0o755);
            h.set_size(fake_elf.len() as u64);
            tarball
                .append_data(&mut h, format!("{root}/{program}"), &fake_elf[..])
                .unwrap();
        }
        tarball.into_inner().unwrap().finish().unwrap();
        create_manifest(&prepare_manifest(&archive).unwrap());

        assert_eq!(input(false).unwrap().version, "0.2.0-beta.101");
        assert!(!output.exists());
        symlink(&archive, &output).unwrap();
        assert!(input(true).is_err());
        assert!(fs::symlink_metadata(&output).unwrap().is_symlink());
        fs::remove_file(&output).unwrap();
        fs::write(&signature, [0u8; 64]).unwrap();
        assert!(input(true).is_err());
        create_manifest(&prepare_manifest(&archive).unwrap());
        assert_eq!(input(true).unwrap().version, "0.2.0-beta.101");
        assert!(input(true).is_err());
        assert_eq!(fs::read_dir(&output).unwrap().count(), 3);
        for (source, target) in [
            (&manifest, output.join(network::MANIFEST)),
            (&signature, output.join(network::SIGNATURE)),
            (&archive, output.join(archive.file_name().unwrap())),
        ] {
            assert_eq!(fs::read(source).unwrap(), fs::read(&target).unwrap());
            assert_eq!(
                fs::metadata(target).unwrap().permissions().mode() & 0o777,
                0o400
            );
        }
    }
}
