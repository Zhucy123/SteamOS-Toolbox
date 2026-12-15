//! Regular-file ESP image custody. Never opens a disk device for imaging or
//! restoration, never mounts an image, and never edits an existing file.
use super::{drafts, file, private, snapshot};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const IMAGE: &str = "ESP.img";
const NOTE: &str = "image-v1.json";
pub(super) const MAX: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Debug)]
pub enum Image {
    Import(PathBuf),
    Capture(super::image_device::Selection),
    Verify(String),
    Rehearse(String),
}

impl Image {
    pub(super) fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        if op == "esp-image-capture" {
            return super::image_device::Selection::parse(target).map(Self::Capture);
        }
        if op == "esp-image-import" {
            let path = PathBuf::from(target);
            if !crate::safe_fs::reviewable_image_path(target) {
                return Err("Use an absolute path to a previously captured regular FAT32 image.");
            }
            return Ok(Self::Import(path));
        }
        let id = target
            .strip_prefix("esp-image-")
            .filter(|id| {
                (5..=24).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
            })
            .ok_or("Use the local esp-image-ID folder name, not a path.")?;
        let id = format!("esp-image-{id}");
        match op {
            "esp-image-verify" => Ok(Self::Verify(id)),
            "esp-image-rehearse" => Ok(Self::Rehearse(id)),
            _ => Err("Invalid ESP image action."),
        }
    }

    pub(super) fn describe(&self, en: bool) -> String {
        if let Self::Capture(target) = self {
            let rule = if en {
                "Request read-only access to the exact unmounted GPT ESP and write a private raw image only. Authorization may be required. Raw images can contain deleted data."
            } else {
                "申请只读访问指定的未挂载 GPT EFI 分区，只保存私有镜像。系统可能需要授权，原始镜像可能含已删除的数据。"
            };
            return format!("{rule}\n{}", target.describe());
        }
        let (zh, english) = match self {
            Self::Capture(_) => unreachable!(),
            Self::Import(_) => (
                "将已另行取得的 FAT32 分区镜像导入新的私有备份。只接收普通文件，不读取块设备。",
                "Import a previously captured FAT32 partition image as a new private backup. Only accepts a regular file, never a device.",
            ),
            Self::Verify(_) => (
                "核对私有 FAT32 镜像的长度、摘要和引导几何，不写入。",
                "Verify the private FAT32 image size, recorded digest, and boot geometry without writing.",
            ),
            Self::Rehearse(_) => (
                "校验并复制到新私有镜像以演练恢复。不写分区、不挂载、不修改固件。",
                "Verify and reconstruct the image as a new private regular file. No partition writes, mount, or firmware changes.",
            ),
        };
        let source = match self {
            Self::Import(path) => path.display().to_string(),
            Self::Verify(id) | Self::Rehearse(id) => id.clone(),
            Self::Capture(_) => unreachable!(),
        };
        format!("{}\n{source}", if en { english } else { zh })
    }

    pub(super) fn run(&self, home: &Path, uid: u32) -> io::Result<PathBuf> {
        let root = drafts(home, uid)?;
        match self {
            Self::Capture(target) => target.capture(&root),
            Self::Import(path) => {
                let input = regular(path, uid, false)?;
                let note = inspect(&input)?;
                copy(input, &note, &root, ".esp-image-", None, |_| Ok(()))
            }
            Self::Verify(id) | Self::Rehearse(id) => {
                let folder = root.join(id);
                private(&folder, uid, 0o077)?;
                let pinned = snapshot::open_dir(&folder)?;
                let content = snapshot::bounded(&pinned, NOTE.as_ref(), 2048)?;
                let expected: Receipt =
                    serde_json::from_slice(&content).map_err(io::Error::other)?;
                let input = regular(&snapshot::fd_path(&pinned).join(IMAGE), uid, true)?;
                if inspect(&input)? != expected {
                    return Err(bad(
                        "ESP image does not match its recorded digest or geometry.",
                    ));
                }
                if matches!(self, Self::Verify(_)) {
                    Ok(folder)
                } else {
                    copy(
                        input,
                        &expected,
                        &root,
                        ".esp-image-rehearsal-",
                        None,
                        |_| Ok(()),
                    )
                }
            }
        }
    }
}

fn bad(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Geometry {
    sector_bytes: u16,
    sectors: u32,
    volume_id: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    bytes: u64,
    sha512: String,
    fat32: Geometry,
}

fn regular(path: &Path, uid: u32, backup: bool) -> io::Result<File> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.uid() != uid {
        return Err(bad(
            "Expected a user-owned regular image, never a symlink or device.",
        ));
    }
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let opened = f.metadata()?;
    if !opened.is_file()
        || opened.uid() != uid
        || (m.dev(), m.ino()) != (opened.dev(), opened.ino())
        || (backup && (opened.nlink() != 1 || opened.mode() & 0o077 != 0))
        || !(512..=MAX).contains(&opened.len())
    {
        return Err(bad(
            "Unexpected image identity, permissions, or size (maximum 2 GiB).",
        ));
    }
    Ok(f)
}

fn geometry(f: &File, capacity: u64) -> io::Result<Geometry> {
    const BAD: &str = "Unsupported FAT32 volume geometry or inconsistent backup boot sector.";
    let mut primary = [0_u8; 512];
    f.read_exact_at(&mut primary, 0)?;
    let le16 = |at: usize| u16::from_le_bytes(primary[at..at + 2].try_into().unwrap());
    let le32 = |at: usize| u32::from_le_bytes(primary[at..at + 4].try_into().unwrap());
    let bps = le16(11);
    let cluster = primary[13];
    let reserved = le16(14);
    let fats = primary[16];
    let sectors = le32(32);
    let fat_sectors = le32(36);
    let root = le32(44);
    let backup = le16(50);
    let data = u32::from(reserved)
        .checked_add(
            u32::from(fats)
                .checked_mul(fat_sectors)
                .ok_or_else(|| bad(BAD))?,
        )
        .ok_or_else(|| bad(BAD))?;
    if !matches!(bps, 512 | 1024 | 2048 | 4096)
        || !cluster.is_power_of_two()
        || !matches!(fats, 1 | 2)
        || fat_sectors == 0
        || le16(17) != 0
        || le16(19) != 0
        || le16(22) != 0
        || le16(42) != 0
        || !(1..reserved).contains(&backup)
        || primary[510..] != [0x55, 0xaa]
        || primary[82..90] != *b"FAT32   "
        || u64::from(sectors) * u64::from(bps) != capacity
        || data >= sectors
    {
        return Err(bad(BAD));
    }
    let clusters = (sectors - data) / u32::from(cluster);
    if clusters < 65_525
        || !(2..clusters + 2).contains(&root)
        || u64::from(fat_sectors) * u64::from(bps) / 4 < u64::from(clusters) + 2
    {
        return Err(bad(BAD));
    }
    let mut other = [0_u8; 512];
    f.read_exact_at(&mut other, u64::from(backup) * u64::from(bps))?;
    if primary[11..90] != other[11..90] || other[510..] != [0x55, 0xaa] {
        return Err(bad(BAD));
    }
    Ok(Geometry {
        sector_bytes: bps,
        sectors,
        volume_id: format!("{:08X}", le32(67)),
    })
}

fn inspect(file: &File) -> io::Result<Receipt> {
    inspect_sized(file, file.metadata()?.len())
}

fn inspect_sized(mut file: &File, bytes: u64) -> io::Result<Receipt> {
    if !(512..=MAX).contains(&bytes) {
        return Err(bad("ESP image length is outside the supported bounds."));
    }
    let fat32 = geometry(file, bytes)?;
    file.rewind()?;
    let mut hash = Sha512::new();
    if io::copy(&mut file.take(bytes + 1), &mut hash)? != bytes {
        return Err(bad("ESP image length changed while reading."));
    }
    Ok(Receipt {
        bytes,
        sha512: format!("{:x}", hash.finalize()),
        fat32,
    })
}

pub(super) fn capture_device(
    input: File,
    size: u64,
    root: &Path,
    fat: &str,
    source: &super::image_device::Selection,
    recheck: impl Fn(&File) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let evidence = inspect_sized(&input, size)?;
    if evidence.fat32.volume_id != fat.replace('-', "") {
        return Err(bad(
            "The on-disk FAT32 volume identifier does not match the selection.",
        ));
    }
    copy(input, &evidence, root, ".esp-image-", Some(source), recheck)
}

fn copy(
    mut input: File,
    expected: &Receipt,
    root: &Path,
    prefix: &str,
    source: Option<&super::image_device::Selection>,
    recheck: impl Fn(&File) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let temp = tempfile::Builder::new()
        .prefix(prefix)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)?;
    let mut image = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(temp.path().join(IMAGE))?;
    input.rewind()?;
    if io::copy(&mut (&mut input).take(expected.bytes + 1), &mut image)? != expected.bytes {
        return Err(bad("ESP image changed while copying."));
    }
    image.flush()?;
    image.sync_all()?;
    let second = if source.is_some() {
        inspect_sized(&input, expected.bytes)?
    } else {
        inspect(&input)?
    };
    if inspect(&image)? != *expected || second != *expected {
        return Err(bad("ESP image changed while copying or verifying."));
    }
    file(
        temp.path(),
        NOTE,
        &serde_json::to_vec(expected).map_err(io::Error::other)?,
    )?;
    if let Some(source) = source {
        file(
            temp.path(),
            "source-v1.json",
            &serde_json::to_vec(source).map_err(io::Error::other)?,
        )?;
    }
    recheck(&input)?;
    snapshot::open_dir(temp.path())?.sync_all()?;
    snapshot::publish(temp, root)
}
