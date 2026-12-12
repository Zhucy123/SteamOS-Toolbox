//! Export a reviewed Windows-side recovery script. Never execute it from SteamOS.
use crate::{ntfs, ntfs_boot_capture, safe_fs};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
const SCRIPT: &str = include_str!("windows-recovery.ps1");
#[derive(Clone, Debug)]
pub struct Recovery {
    partition: String,
    uuid: String,
}
impl Recovery {
    pub fn parse(target: &str) -> Result<Self, &'static str> {
        let (part, serial) = target
            .split_once('|')
            .ok_or("Use GPT-PARTUUID|NTFS-UUID.")?;
        let partition = ntfs_boot_capture::partition_id(part)?;
        let uuid = ntfs::Selection::parse(serial)?.uuid().to_ascii_uppercase();
        if uuid == "0000000000000000" {
            return Err("Expected a nonzero NTFS UUID.");
        }
        Ok(Self { partition, uuid })
    }
    pub fn describe(&self, en: bool) -> String {
        let text = if en {
            "Export a Windows PowerShell script for this data partition. The Toolbox never runs it. In Windows the default operation checks identity only. Scan separately, and back up your data before any confirmed offline repair. Resume hibernated Windows first and fully shut it down afterward."
        } else {
            "为此数据分区导出 Windows PowerShell 脚本。工具箱不运行脚本。请先恢复休眠的 Windows，默认只核对分区标识。扫描和离线修复需分别操作，修复前请备份数据并关闭占用程序。完成后完整关闭 Windows。"
        };
        format!("{text}\nPARTUUID={}  NTFS={}", self.partition, self.uuid)
    }
    pub fn export(&self) -> io::Result<String> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 {
            return Err(io::Error::other("Use the desktop account."));
        }
        let vol = ntfs::exact_volume(&self.uuid)?;
        if !vol
            .partuuid()
            .is_some_and(|part| part.eq_ignore_ascii_case(&self.partition))
        {
            return Err(io::Error::other(
                "The NTFS UUID and GPT PARTUUID do not match.",
            ));
        }
        let (file, sha) = self.save(&ntfs::user_home()?, uid)?;
        Ok(format!("{}\nSHA-256 {sha}", file.display()))
    }
    fn save(&self, home: &Path, uid: u32) -> io::Result<(PathBuf, String)> {
        let data = SCRIPT
            .replace("__GPT__", &self.partition)
            .replace("__NTFS__", &self.uuid)
            .replace("\r\n", "\n")
            .replace('\n', "\r\n");
        let sha = format!("{:x}", Sha256::digest(data.as_bytes()));
        let root = ntfs::draft_root(home, uid)?;
        let stage = tempfile::Builder::new()
            .prefix(".ntfs-windows-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(&root)?;
        ntfs::new_file(stage.path(), "Check-DataVolume.ps1", data.as_bytes())?;
        ntfs::new_file(
            stage.path(),
            "SHA256SUMS",
            format!("{sha}  Check-DataVolume.ps1\n").as_bytes(),
        )?;
        File::open(stage.path())?.sync_all()?;
        let dest = root.join(
            stage
                .path()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .trim_start_matches('.'),
        );
        safe_fs::rename_new(stage.path(), &dest)?;
        File::open(root)?.sync_all()?;
        Ok((dest.join("Check-DataVolume.ps1"), sha))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn script_only_interpolates_checked_ids_and_no_drive_letter() {
        let home = tempfile::tempdir().unwrap();
        let part = "12345678-1234-1234-1234-123456789abc";
        for id in [
            "0000000000000000",
            "1234567890ABCDEF'",
            "1234567890ABCD;F",
            "bad|extra",
        ] {
            assert!(Recovery::parse(&format!("{part}|{id}")).is_err());
        }
        let item = Recovery::parse(&format!("{part}|0123456789abcdef")).unwrap();
        let uid = unsafe { libc::geteuid() };
        let (file, hash) = item.save(home.path(), uid).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(hash, format!("{:x}", Sha256::digest(text.as_bytes())));
        assert!(
            text.contains(part)
                && text.contains("'0123456789ABCDEF'")
                && !text.contains("__NTFS__")
        );
        assert!(text.is_ascii() && text.contains("OfflineScanAndFix -Confirm"));
        assert_ne!(item.save(home.path(), uid).unwrap().0, file);
    }
}
