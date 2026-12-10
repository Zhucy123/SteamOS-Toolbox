//! Repair rehearsal for exactly two bytes in a new, private regular-file copy.
use crate::{ntfs, ntfs_flags};
use serde::Serialize;
use sha2::{Digest, Sha512};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Component, Path, PathBuf},
};

const CAP: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Request {
    volume: ntfs::Selection,
    input: PathBuf,
    selected: ntfs_flags::BootTrailer,
}

impl Request {
    pub fn parse(target: &str, backup: bool) -> Result<Self, &'static str> {
        let (uuid, p) = target
            .split_once('|')
            .ok_or("Use NTFS-UUID|/absolute/image.img.")?;
        let p = PathBuf::from(p);
        if !p.is_absolute()
            || p.extension().is_none_or(|ext| ext != "img")
            || p.starts_with("/dev")
            || p.starts_with("/proc")
            || p.starts_with("/sys")
            || p.components().any(|c| c == Component::ParentDir)
            || p.as_os_str()
                .as_encoded_bytes()
                .iter()
                .any(|b| b.is_ascii_control() || *b == b'|')
        {
            return Err("Use a regular .img file, not a device or special path.");
        }
        Ok(Self {
            volume: ntfs::Selection::parse(uuid)?,
            input: p,
            selected: if backup {
                ntfs_flags::BootTrailer::Backup
            } else {
                ntfs_flags::BootTrailer::Primary
            },
        })
    }

    pub fn describe(&self, en: bool) -> &'static str {
        match (self.selected, en) {
            (ntfs_flags::BootTrailer::Primary, true) => {
                "Rehearse restoring only the missing primary NTFS boot-sector trailer on a new private regular-file copy. Does not verify hibernation, repair Windows files, mount, or write the source or any device."
            }
            (ntfs_flags::BootTrailer::Backup, true) => {
                "Rehearse restoring only the missing backup NTFS boot-sector trailer on a new private regular-file copy. Does not verify hibernation, repair Windows files, mount, or write the source or any device."
            }
            (ntfs_flags::BootTrailer::Primary, false) => {
                "仅在新的私有普通文件副本中演练恢复 NTFS 主引导扇区末尾两字节。不判断 Windows 休眠、不修复文件、不挂载、不写源文件或设备。"
            }
            (ntfs_flags::BootTrailer::Backup, false) => {
                "仅在新的私有普通文件副本中演练恢复 NTFS 备份引导扇区末尾两字节。不判断 Windows 休眠、不修复文件、不挂载、不写源文件或设备。"
            }
        }
    }

    pub fn execute(&self) -> io::Result<PathBuf> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 {
            return Err(io::Error::other("Run the Toolbox as a regular user."));
        }
        self.rehearse(&ntfs::user_home()?, uid)
    }

    fn rehearse(&self, home: &Path, uid: u32) -> io::Result<PathBuf> {
        let mut source = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&self.input)?;
        let metadata = source.metadata()?;
        let size = metadata.len();
        if !metadata.is_file()
            || metadata.uid() != uid
            || metadata.nlink() != 1
            || metadata.mode() & 0o022 != 0
            || !(1024..=CAP).contains(&size)
            || size % 512 != 0
        {
            return Err(io::Error::other(
                "Expected a user-owned regular NTFS partition image of at most 2 GiB.",
            ));
        }
        let uuid = self.volume.uuid();
        let at = ntfs_flags::missing_boot_trailer(&source, size, uuid, self.selected)?;
        let trailer = [0x55, 0xaa];
        let root = ntfs::draft_root(home, uid)?;
        let stage = tempfile::Builder::new()
            .prefix(".ntfs-boot-rehearsal-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&root)?;
        let path = stage.path().join("image-copy.img");
        let mut copy = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        let before = copy_and_hash(&mut source, Some(&mut copy), size)?;
        if ntfs_flags::missing_boot_trailer(&copy, size, uuid, self.selected)? != at {
            return Err(io::Error::other(
                "The copied image no longer matches the recognized input.",
            ));
        }
        copy.write_all_at(&trailer, at)?;
        copy.sync_all()?;
        ntfs_flags::inspect(&copy, size, uuid)?;
        copy.rewind()?;
        let after = copy_and_hash(&mut copy, None, size)?;
        let mut expected = Sha512::new();
        let mut prospective = source.try_clone()?;
        prospective.rewind()?;
        let prefix = io::copy(&mut (&mut prospective).take(at), &mut expected)?;
        let mut original_trailer = [0; 2];
        prospective.read_exact(&mut original_trailer)?;
        expected.update(trailer);
        let remaining = io::copy(
            &mut (&mut prospective).take(size - at - 2 + 1),
            &mut expected,
        )?;
        prospective.rewind()?;
        if prefix != at
            || original_trailer != [0, 0]
            || remaining != size - at - 2
            || format!("{:x}", expected.finalize()) != after
            || copy_and_hash(&mut prospective, None, size)? != before
        {
            return Err(io::Error::other(
                "The source or rehearsal changed; no output was published.",
            ));
        }
        #[derive(Serialize)]
        struct Receipt<'a> {
            uuid: &'a str,
            bytes: u64,
            source_sha512: &'a str,
            output_sha512: &'a str,
            changed_offsets: [u64; 2],
            boot_sector: &'static str,
            hibernation_checked: bool,
        }
        let receipt = Receipt {
            uuid,
            bytes: size,
            source_sha512: &before,
            output_sha512: &after,
            changed_offsets: [at, at + 1],
            boot_sector: match self.selected {
                ntfs_flags::BootTrailer::Primary => "primary",
                ntfs_flags::BootTrailer::Backup => "backup",
            },
            hibernation_checked: false,
        };
        ntfs::new_file(
            stage.path(),
            "rehearsal-v1.json",
            &serde_json::to_vec(&receipt).map_err(io::Error::other)?,
        )?;
        File::open(stage.path())?.sync_all()?;
        let name = stage
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix('.'))
            .ok_or_else(|| io::Error::other("Invalid staging directory."))?;
        let dest = root.join(name);
        crate::safe_fs::rename_new(stage.path(), &dest)?;
        File::open(&root)?.sync_all()?;
        Ok(dest)
    }
}

fn copy_and_hash(input: &mut File, mut output: Option<&mut File>, size: u64) -> io::Result<String> {
    let mut hash = Sha512::new();
    let mut input = input.take(size + 1);
    let mut n = 0;
    let mut bytes = [0; 128 * 1024];
    loop {
        let count = input.read(&mut bytes)?;
        if count == 0 {
            break;
        }
        n += count as u64;
        if n > size {
            return Err(io::Error::other("The image grew during the copy."));
        }
        hash.update(&bytes[..count]);
        if let Some(out) = &mut output {
            out.write_all(&bytes[..count])?;
        }
    }
    if n != size {
        return Err(io::Error::other("The image size changed."));
    }
    Ok(format!("{:x}", hash.finalize()))
}
