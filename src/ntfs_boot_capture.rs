//! Preserve only the two verified NTFS boot sectors for later diagnosis.
use crate::{ntfs, ntfs_flags, safe_fs};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions, Permissions},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

pub(crate) fn partition_id(value: &str) -> Result<String, &'static str> {
    if value.len() != 36
        || !value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        || value.bytes().all(|b| matches!(b, b'0' | b'-'))
    {
        return Err("Use a nonzero GPT PARTUUID and the NTFS UUID, separated by |.");
    }
    Ok(value.to_ascii_lowercase())
}

#[derive(Serialize)]
struct Receipt<'a> {
    format: &'static str,
    partition_uuid: &'a str,
    ntfs_uuid: &'a str,
    partition_bytes: u64,
    sector_bytes: u16,
    backup_offset: u64,
    primary_sha256: String,
    backup_sha256: String,
    boot_status: &'static str,
    windows_hibernation_checked: bool,
    filesystem_repair_performed: bool,
}

pub(crate) fn save(
    source: &File,
    size: u64,
    uuid: &str,
    partition: &str,
    home: &Path,
    uid: u32,
    recheck: impl Fn() -> io::Result<()>,
) -> io::Result<PathBuf> {
    let flags = unsafe { libc::fcntl(source.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 || flags & libc::O_ACCMODE != libc::O_RDONLY || flags & libc::O_PATH != 0 {
        return Err(io::Error::other("A read-only sector source is required."));
    }
    recheck()?;
    let evidence = ntfs_flags::boot_evidence(source, size, uuid)?;
    let root = ntfs::draft_root(home, uid)?;
    let pinned = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&root)?;
    let local = pinned.metadata()?;
    if !local.is_dir()
        || local.uid() != uid
        || local.mode() & 0o077 != 0
        || local.dev() == source.metadata()?.rdev()
    {
        return Err(io::Error::other(
            "Expected private storage outside the selected device.",
        ));
    }
    let fd_root = PathBuf::from(format!("/proc/self/fd/{}", pinned.as_raw_fd()));
    let scratch = tempfile::Builder::new()
        .prefix(".ntfs-boot-")
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(&fd_root)?;
    ntfs::new_file(scratch.path(), "primary.bin", &evidence.primary)?;
    ntfs::new_file(scratch.path(), "backup.bin", &evidence.backup)?;
    let record = Receipt {
        format: "steamos-toolbox-ntfs-boot-evidence-v1",
        partition_uuid: partition,
        ntfs_uuid: uuid,
        partition_bytes: size,
        sector_bytes: 512,
        backup_offset: size - 512,
        primary_sha256: format!("{:x}", Sha256::digest(evidence.primary)),
        backup_sha256: format!("{:x}", Sha256::digest(evidence.backup)),
        boot_status: evidence.status,
        windows_hibernation_checked: false,
        filesystem_repair_performed: false,
    };
    ntfs::new_file(
        scratch.path(),
        "receipt.json",
        &serde_json::to_vec_pretty(&record).map_err(io::Error::other)?,
    )?;
    File::open(scratch.path())?.sync_all()?;

    recheck()?;
    if ntfs_flags::boot_evidence(source, size, uuid)? != evidence {
        return Err(io::Error::other(
            "The boot sectors changed; no bundle was published.",
        ));
    }
    let name = scratch
        .path()
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix('.'))
        .ok_or_else(|| io::Error::other("Invalid capture folder name."))?;
    let published = root.join(name);
    safe_fs::rename_new(scratch.path(), &fd_root.join(name))?;
    let _keep = scratch.keep();
    pinned.sync_all().map_err(|e| io::Error::other(format!(
        "The bundle was created at {} but syncing its parent failed: {e}. Check the saved files before use.",
        published.display()
    )))?;
    Ok(published)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::FileExt};

    #[test]
    fn saves_only_selected_partition_sectors_private_and_refuses_mismatches() {
        let tmp = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let size = 64 * 1024 * 1024;
        let serial = 0x0123456789abcdefu64;
        let uuid = format!("{serial:016X}");
        let part = partition_id("54691E8A-47A0-4D97-8899-902445CABEF1").unwrap();
        assert!(partition_id("00000000-0000-0000-0000-000000000000").is_err());
        let img = tmp.path().join("scratch.img");
        let rw = File::create_new(&img).unwrap();
        rw.set_len(size).unwrap();
        let mut header = [0; 512];
        header[3..11].copy_from_slice(b"NTFS    ");
        header[11..13].copy_from_slice(&512u16.to_le_bytes());
        header[13] = 8;
        header[40..48].copy_from_slice(&(size / 512 - 1).to_le_bytes());
        header[48..56].copy_from_slice(&4u64.to_le_bytes());
        header[56..64].copy_from_slice(&128u64.to_le_bytes());
        header[64] = 0xf6;
        header[72..80].copy_from_slice(&serial.to_le_bytes());
        header[510..].copy_from_slice(&[0x55, 0xaa]);
        rw.write_all_at(&header, 0).unwrap();
        rw.write_all_at(&header, size - 512).unwrap();
        rw.write_all_at(b"private user data substitute", 64 * 512)
            .unwrap();
        let ro = File::open(&img).unwrap();
        assert!(save(&rw, size, &uuid, &part, tmp.path(), uid, || Ok(())).is_err());
        assert!(save(&ro, size - 512, &uuid, &part, tmp.path(), uid, || Ok(())).is_err());
        assert!(
            save(
                &ro,
                size,
                "0000000000000001",
                &part,
                tmp.path(),
                uid,
                || Ok(())
            )
            .is_err()
        );
        let count = std::cell::Cell::new(0);
        assert!(
            save(&ro, size, &uuid, &part, tmp.path(), uid, || {
                if count.replace(count.get() + 1) == 1 {
                    rw.write_all_at(&[0; 512], size - 512)?;
                }
                Ok(())
            })
            .is_err()
        );
        let root = ntfs::draft_root(tmp.path(), uid).unwrap();
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
        let bundle = save(&ro, size, &uuid, &part, tmp.path(), uid, || Ok(())).unwrap();
        assert_eq!(fs::read_dir(&bundle).unwrap().count(), 3);
        assert_eq!(fs::read(bundle.join("primary.bin")).unwrap(), header);
        assert_eq!(fs::read(bundle.join("backup.bin")).unwrap(), [0; 512]);
        assert_eq!(fs::metadata(&bundle).unwrap().mode() & 0o777, 0o700);
        for file in ["primary.bin", "backup.bin", "receipt.json"] {
            assert_eq!(fs::metadata(bundle.join(file)).unwrap().mode() & 0o077, 0);
        }
        let receipt: serde_json::Value =
            serde_json::from_slice(&fs::read(bundle.join("receipt.json")).unwrap()).unwrap();
        assert_eq!(receipt["boot_status"], "zeroed-backup");
        assert_eq!(receipt["backup_offset"], size - 512);
        assert_eq!(
            receipt["primary_sha256"],
            format!("{:x}", Sha256::digest(header))
        );
        assert_eq!(receipt["windows_hibernation_checked"], false);
        let mut source = [0; 512];
        ro.read_exact_at(&mut source, size - 512).unwrap();
        assert_eq!(source, [0; 512]);
        let mut marker = [0; 28];
        ro.read_exact_at(&mut marker, 64 * 512).unwrap();
        assert_eq!(&marker, b"private user data substitute");
    }
}
