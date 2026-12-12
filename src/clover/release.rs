//! Offline preparation of one pinned official Clover x86-64 EFI executable.
//! It is never loaded, copied to an ESP or offered as an installed boot entry.
use super::{drafts, file, private, snapshot};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::{self, Cursor, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const VERSION: &str = "5176";
const ARCHIVE: &str = "CLOVERX64.efi.zip";
const LOADER: &str = "CLOVERX64.efi";
const RECEIPT: &str = "clover-release-v1.json";
const ARCHIVE_LEN: u64 = 742_952;
pub(super) const LOADER_LEN: u64 = 1_569_920;
const ZIP_SHA: &str = "9e3f8bd9c5cf2ec5d8bfdaf31ccf97c840153508ffb309e359844ae3513a82c0";
const LOADER_SHA: &str = "62320b98e72ab7c22f75b2896cfe384894e7200fdefc6d901c154c5bd56e135d";
const URL: &str =
    "https://github.com/CloverHackyColor/CloverBootloader/releases/download/5176/CLOVERX64.efi.zip";

#[derive(Clone, Debug)]
pub enum Release {
    Stage(PathBuf),
    Verify(String),
    Rehearse(String),
}

impl Release {
    pub(super) fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        match op {
            "clover-release-stage" => {
                let path = Path::new(target);
                if !path.is_absolute()
                    || path.file_name() != Some(OsStr::new(ARCHIVE))
                    || path.as_os_str().len() > 4096
                    || target.chars().any(char::is_control)
                    || path
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    return Err("Use the absolute path to the official CLOVERX64.efi.zip file.");
                }
                Ok(Self::Stage(path.to_path_buf()))
            }
            "clover-release-verify" | "clover-release-rehearse" => target
                .strip_prefix("clover-release-")
                .filter(|x| {
                    (5..=24).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_alphanumeric())
                })
                .map(|_| {
                    if op == "clover-release-verify" {
                        Self::Verify(target.to_owned())
                    } else {
                        Self::Rehearse(target.to_owned())
                    }
                })
                .ok_or("Use the clover-release- folder name shown by the staging operation."),
            _ => Err("Unknown Clover release operation."),
        }
    }

    pub(super) fn describe(&self, en: bool) -> String {
        match (self, en) {
            (Self::Stage(_), true) => format!(
                "Verify the official Clover {VERSION} archive and save only its verified x86-64 UEFI loader in a private directory. No EFI or firmware changes."
            ),
            (Self::Stage(_), false) => format!(
                "校验 Clover {VERSION} 官方文件，仅将校验后的 x86-64 引导文件保存到私有目录。不写入 EFI 或修改固件设置。"
            ),
            (Self::Rehearse(_), true) => "Create a private UEFI rehearsal file tree for a disposable VM. Includes a virtual-media fallback path and no drivers, scripts, or automatic OS selection. Never write this rehearsal to a system EFI partition.".into(),
            (Self::Rehearse(_), false) => "在私有目录生成 Clover 引导演练文件。仅用于单独的 VM。不自动启动系统，不写入 EFI 分区。".into(),
            (Self::Verify(_), true) => format!(
                "Verify that the private Clover {VERSION} stage still contains only the original x86-64 loader and exact release record. Does not write EFI."
            ),
            (Self::Verify(_), false) => {
                format!("重新校验 Clover {VERSION} 的引导文件与发行记录。不写入 EFI。")
            }
        }
    }
    pub(super) fn run(&self, home: &Path, uid: u32) -> io::Result<PathBuf> {
        match self {
            Self::Stage(zip) => stage(&read_archive(zip)?, home, uid),
            Self::Rehearse(id) => {
                let root = drafts(home, uid)?;
                let loader = verified_private_loader(&root.join(id), uid)?;
                prepare_rehearsal(&root, &loader)
            }
            Self::Verify(id) => {
                let path = drafts(home, uid)?.join(id);
                verified_private_loader(&path, uid)?;
                Ok(path)
            }
        }
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Clover release, architecture, or recorded bytes do not match the pinned official release.",
    )
}

fn read_archive(path: &Path) -> io::Result<Vec<u8>> {
    let input = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let meta = input.metadata()?;
    if !meta.is_file() || meta.len() != ARCHIVE_LEN || path.canonicalize()? != path {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    input.take(ARCHIVE_LEN + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn pe(bytes: &[u8]) -> bool {
    let Some(at) = bytes
        .get(0x3c..0x40)
        .and_then(|x| x.try_into().ok())
        .map(u32::from_le_bytes)
        .map(|x| x as usize)
    else {
        return false;
    };
    if bytes.get(..2) != Some(b"MZ") || !(0x40..=65536).contains(&at) {
        return false;
    }
    let Some(coff) = bytes.get(at..at + 24) else {
        return false;
    };
    let len = usize::from(u16::from_le_bytes([coff[20], coff[21]]));
    let Some(optional) = bytes.get(at + 24..at + 24 + len) else {
        return false;
    };
    coff.get(..6) == Some(b"PE\0\0\x64\x86")
        && coff[22] & 2 == 2 // IMAGE_FILE_EXECUTABLE_IMAGE
        && optional.get(..2) == Some(b"\x0b\x02") // PE32+
        && optional.get(68..70) == Some(b"\x0a\x00") // EFI application, not a driver
}

pub(super) fn official_loader(bytes: &[u8]) -> bool {
    bytes.len() as u64 == LOADER_LEN && hex(bytes) == LOADER_SHA && pe(bytes)
}

// Official 5175 standalone x86-64 bootloader (not an installer).
// https://github.com/CloverHackyColor/CloverBootloader/releases/tag/5175
pub(super) fn previous_official_loader(bytes: &[u8]) -> bool {
    bytes.len() == 1_571_904
        && hex(bytes) == "aece0c67800e97ddd2ea0480a17199dced42a4e5243d9e4c67afa349064e7968"
        && pe(bytes)
}

fn verified_loader(archive: &[u8]) -> io::Result<Vec<u8>> {
    if archive.len() as u64 != ARCHIVE_LEN || hex(archive) != ZIP_SHA {
        return Err(invalid());
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(io::Error::other)?;
    if zip.len() != 1 {
        return Err(invalid());
    }
    let member = zip.by_index(0).map_err(io::Error::other)?;
    // Read one exact file only; never extract archive paths or apply mode bits.
    if member.name_raw() != LOADER.as_bytes()
        || !member.is_file()
        || member.is_symlink()
        || member.size() != LOADER_LEN
    {
        return Err(invalid());
    }
    let mut loader = Vec::with_capacity(LOADER_LEN as usize);
    member.take(LOADER_LEN + 1).read_to_end(&mut loader)?;
    if loader.len() as u64 != LOADER_LEN || hex(&loader) != LOADER_SHA || !pe(&loader) {
        return Err(invalid());
    }
    Ok(loader)
}

#[derive(Serialize)]
struct Record {
    release: &'static str,
    source: &'static str,
    archive_sha256: &'static str,
    loader_sha256: &'static str,
    loader_bytes: u64,
}
fn record() -> io::Result<Vec<u8>> {
    serde_json::to_vec_pretty(&Record {
        release: VERSION,
        source: URL,
        archive_sha256: ZIP_SHA,
        loader_sha256: LOADER_SHA,
        loader_bytes: LOADER_LEN,
    })
    .map_err(io::Error::other)
}

pub(super) fn verified_private_loader(path: &Path, uid: u32) -> io::Result<Vec<u8>> {
    private(path, uid, 0o077)?;
    let dir = snapshot::open_dir(path)?;
    let base = snapshot::fd_path(&dir);
    let mut names = fs::read_dir(&base)?
        .map(|e| e.map(|ent| ent.file_name()))
        .take(3)
        .collect::<io::Result<Vec<_>>>()?;
    names.sort_unstable();
    if names != [OsStr::new(LOADER), OsStr::new(RECEIPT)] {
        return Err(invalid());
    }
    for name in &names {
        let m = fs::symlink_metadata(base.join(name))?;
        if !m.is_file() || m.uid() != uid || m.nlink() != 1 || m.mode() & 0o7777 != 0o600 {
            return Err(invalid());
        }
    }
    let snapshot = snapshot::bounded(&dir, OsStr::new(RECEIPT), 4096)?;
    let loader = snapshot::bounded(&dir, OsStr::new(LOADER), LOADER_LEN)?;
    if snapshot != record()?
        || loader.len() as u64 != LOADER_LEN
        || hex(&loader) != LOADER_SHA
        || !pe(&loader)
    {
        return Err(invalid());
    }
    Ok(loader)
}

fn stage(archive: &[u8], home: &Path, uid: u32) -> io::Result<PathBuf> {
    let loader = verified_loader(archive)?;
    let root = drafts(home, uid)?;
    let stage = tempfile::Builder::new()
        .prefix(".clover-release-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(&root)?;
    file(stage.path(), LOADER, &loader)?;
    file(stage.path(), RECEIPT, &record()?)?;
    verified_private_loader(stage.path(), uid)?;
    snapshot::open_dir(stage.path())?.sync_all()?;
    snapshot::publish(stage, &root)
}

// The vendor documents -1 as a visible menu with automatic boot disabled.
pub(super) const VM_CONFIG: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>Boot</key>
  <dict><key>Timeout</key><integer>-1</integer></dict>
  <key>GUI</key>
  <dict><key>TextOnly</key><true/></dict>
</dict>
</plist>
"#;

fn prepare_rehearsal(root: &Path, loader: &[u8]) -> io::Result<PathBuf> {
    let work = tempfile::Builder::new()
        .prefix(".clover-vm-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)?;
    for path in ["EFI", "EFI/BOOT", "EFI/CLOVER"] {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(work.path().join(path))?;
    }
    file(&work.path().join("EFI/BOOT"), "BOOTX64.EFI", loader)?;
    file(&work.path().join("EFI/CLOVER"), LOADER, loader)?;
    file(&work.path().join("EFI/CLOVER"), "config.plist", VM_CONFIG)?;
    file(work.path(), "clover-release-v1.json", &record()?)?;
    // Only the private VM tree receives a fallback boot path. No machine
    // mount, disk device, or virtual firmware state is touched by the app.
    for path in ["EFI/BOOT", "EFI/CLOVER", "EFI", ""] {
        snapshot::open_dir(&work.path().join(path))?.sync_all()?;
    }
    snapshot::publish(work, root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_unpinned_archive_and_non_x64_uefi_image() {
        assert!(verified_loader(&vec![0; ARCHIVE_LEN as usize]).is_err());
        assert!(!pe(&[]));
        let mut binary = [0u8; 160];
        binary[..2].copy_from_slice(b"MZ");
        binary[60] = 64;
        binary[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        binary[84] = 72;
        binary[86] = 2;
        binary[88..90].copy_from_slice(b"\x0b\x02");
        binary[156] = 10;
        assert!(pe(&binary));
        binary[68] = 0x4c;
        assert!(!pe(&binary));
        binary[68] = 0x64;
        binary[156] = 11;
        assert!(!pe(&binary));
    }
}
