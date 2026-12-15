//! Boot redundancy repair rehearsal in a new private regular-file copy.
use crate::{ntfs, ntfs_flags};
use serde::Serialize;
use sha2::{Digest, Sha512};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const CAP: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Request {
    volume: ntfs::Selection,
    input: PathBuf,
    selected: ntfs_flags::BootTrailer,
    damage: ntfs_flags::BootDamage,
}

impl Request {
    pub fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        use ntfs_flags::{BootDamage::*, BootTrailer::*};
        let (selected, damage) = match op {
            "ntfs-image-boot-rehearse" => (Primary, Trailer),
            "ntfs-image-backup-boot-rehearse" => (Backup, Trailer),
            "ntfs-image-zeroed-primary-rehearse" => (Primary, Sector),
            "ntfs-image-zeroed-backup-rehearse" => (Backup, Sector),
            _ => return Err("Unknown NTFS image action."),
        };
        let (uuid, p) = target
            .split_once('|')
            .ok_or("Use NTFS-UUID|/absolute/image.img.")?;
        if !crate::safe_fs::reviewable_image_path(p)
            || Path::new(p).extension().is_none_or(|ext| ext != "img")
        {
            return Err("Use a regular .img file, not a device or special path.");
        }
        Ok(Self {
            volume: ntfs::Selection::parse(uuid)?,
            input: PathBuf::from(p),
            selected,
            damage,
        })
    }

    pub fn describe(&self, en: bool) -> String {
        format!(
            "{}\nNTFS UUID={} · {}",
            self.description(en),
            self.volume.uuid(),
            self.input.display()
        )
    }

    fn description(&self, en: bool) -> &'static str {
        use ntfs_flags::{BootDamage::*, BootTrailer::*};
        match (self.damage, self.selected, en) {
            (Sector, Primary, true) => {
                "Rehearse rebuilding an all-zero primary NTFS boot sector from the intact backup, in a new private file. Does not verify hibernation, mount, or write the source or any device."
            }
            (Sector, Backup, true) => {
                "Rehearse rebuilding an all-zero backup NTFS boot sector from the intact primary, in a new private file. Does not verify hibernation, mount, or write the source or any device."
            }
            (Sector, Primary, false) => {
                "从完整备份扇区重建全零的 NTFS 主引导扇区，仅生成私有副本。不判断休眠、不挂载，不改源文件或设备。"
            }
            (Sector, Backup, false) => {
                "从完整主引导扇区重建全零的 NTFS 备份引导扇区，仅生成私有副本。不判断休眠、不挂载，不改源文件或设备。"
            }
            (Trailer, Primary, true) => {
                "Rehearse restoring only the missing primary NTFS boot-sector trailer on a new private regular-file copy. Does not verify hibernation, repair Windows files, mount, or write the source or any device."
            }
            (Trailer, Backup, true) => {
                "Rehearse restoring only the missing backup NTFS boot-sector trailer on a new private regular-file copy. Does not verify hibernation, repair Windows files, mount, or write the source or any device."
            }
            (Trailer, Primary, false) => {
                "仅在新的私有普通文件副本中演练恢复 NTFS 主引导扇区末尾两字节。不判断 Windows 休眠、不修复文件、不挂载、不写源文件或设备。"
            }
            (Trailer, Backup, false) => {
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
        let expected = fs::symlink_metadata(&self.input)?;
        if !expected.is_file() || expected.uid() != uid {
            return Err(io::Error::other(
                "Expected your regular NTFS image, not a link or device.",
            ));
        }
        let mut source = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&self.input)?;
        let metadata = source.metadata()?;
        let size = metadata.len();
        if !metadata.is_file()
            || (expected.dev(), expected.ino()) != (metadata.dev(), metadata.ino())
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
        let patch = ntfs_flags::zeroed_boot_patch(&source, size, uuid, self.selected, self.damage)?;
        let at = patch.offset;
        let end = at + patch.bytes.len() as u64;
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
        if ntfs_flags::zeroed_boot_patch(&copy, size, uuid, self.selected, self.damage)? != patch {
            return Err(io::Error::other(
                "The copied image no longer matches the recognized input.",
            ));
        }
        copy.write_all_at(&patch.bytes, at)?;
        copy.sync_all()?;
        ntfs_flags::inspect(&copy, size, uuid)?;
        copy.rewind()?;
        let after = copy_and_hash(&mut copy, None, size)?;
        let mut expected = Sha512::new();
        let mut prospective = source.try_clone()?;
        prospective.rewind()?;
        let prefix = io::copy(&mut (&mut prospective).take(at), &mut expected)?;
        let mut original = vec![0; patch.bytes.len()];
        prospective.read_exact(&mut original)?;
        expected.update(&patch.bytes);
        let remaining = io::copy(&mut (&mut prospective).take(size - end + 1), &mut expected)?;
        prospective.rewind()?;
        if prefix != at
            || original.iter().any(|&b| b != 0)
            || remaining != size - end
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
            #[serde(skip_serializing_if = "Option::is_none")]
            changed_offsets: Option<[u64; 2]>,
            #[serde(skip_serializing_if = "Option::is_none")]
            rebuilt_range: Option<[u64; 2]>,
            boot_sector: &'static str,
            hibernation_checked: bool,
        }
        let receipt = Receipt {
            uuid,
            bytes: size,
            source_sha512: &before,
            output_sha512: &after,
            changed_offsets: matches!(self.damage, ntfs_flags::BootDamage::Trailer)
                .then_some([at, at + 1]),
            rebuilt_range: matches!(self.damage, ntfs_flags::BootDamage::Sector)
                .then_some([at, end]),
            boot_sector: match self.selected {
                ntfs_flags::BootTrailer::Primary => "primary",
                ntfs_flags::BootTrailer::Backup => "backup",
            },
            hibernation_checked: false,
        };
        ntfs::new_file(
            stage.path(),
            match self.damage {
                ntfs_flags::BootDamage::Trailer => "rehearsal-v1.json",
                ntfs_flags::BootDamage::Sector => "rehearsal-v2.json",
            },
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
