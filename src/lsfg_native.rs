//! Stage the publisher's native Vulkan layer without enabling it for any app.
use crate::{ntfs_session, safe_fs};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const URL: &str = "https://builds.lsfg-vk.dev/lsfg-vk-2.0.0.tar.xz";
const SHA: &str = "08bdbdf373a111022df87dac7aa87e3b564bb841f961552e3ca85fea12b5aa74";
const BYTES: u64 = 561348;
const MANIFEST_DIR: &str = "share/vulkan/implicit_layer.d";
const FILES: [&str; 4] = [
    "lib/liblsfg-vk-layer.so",
    "lib/liblsfg-vk-layer.x86.so",
    "share/vulkan/implicit_layer.d/VkLayer_LSFGVK_frame_generation.json",
    "share/vulkan/implicit_layer.d/VkLayer_LSFGVK_frame_generation.x86.json",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Stage,
    Park,
    Restore,
}

impl Request {
    pub fn parse(op: &str) -> Result<Self, &'static str> {
        match op {
            "lsfg-native-install" => Ok(Self::Stage),
            "lsfg-native-remove" => Ok(Self::Park),
            "lsfg-native-restore" => Ok(Self::Restore),
            _ => Err("Unknown native LSFG-VK operation."),
        }
    }

    pub fn describe(self, en: bool) -> String {
        match (self, en) {
            (Self::Stage, true) => "Verify the pinned official LSFG-VK archive and stage only its libraries and manifests privately. Do not enable the Vulkan layer, change game launch options, install a plug-in, or alter Steam licenses.".into(),
            (Self::Stage, false) => "校验固定的 LSFG-VK 官方归档，将动态库和清单放到私有目录。不自动启用 Vulkan 层，不改启动参数、插件或 Steam 许可。".into(),
            (Self::Park, true) => "Park the verified Toolbox layer directory as a backup. Quit Steam first; no outside files or game settings are touched.".into(),
            (Self::Park, false) => "将已验证的工具箱图形层目录移入备份。请先退出 Steam，不改外部文件或游戏设置。".into(),
            (Self::Restore, true) => "Restore only the verified private layer backup, without overwriting an existing directory.".into(),
            (Self::Restore, false) => "仅恢复工具箱经验证的图形层备份，不覆盖现有目录。".into(),
        }
    }

    pub fn execute(self, cancel: &AtomicBool) -> io::Result<String> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 || !cfg!(target_arch = "x86_64") {
            return Err(io::Error::other(
                "Run the Toolbox as a regular x86_64 desktop user.",
            ));
        }
        let home =
            PathBuf::from(env::var_os("HOME").ok_or_else(|| io::Error::other("HOME missing."))?)
                .canonicalize()?;
        let root = real_root(&home, uid)?;
        let _lock = ntfs_session::lock(&root.join(".install.lock"), uid)?;
        let active = root.join("active");
        let backup = root.join("parked");
        match self {
            Self::Stage => {
                if present(&active)? || present(&backup)? {
                    return Err(io::Error::other(
                        "A private stage or backup already exists. Restore or archive it first.",
                    ));
                }
                let data = download(cancel)?;
                stage(&root, &active, &data, cancel)?;
                Ok(format!(
                    "{} (private, not enabled)",
                    active.join(MANIFEST_DIR).display()
                ))
            }
            Self::Park | Self::Restore => {
                safe_fs::require_steam_closed()?;
                let (from, to) = if self == Self::Park {
                    (&active, &backup)
                } else {
                    (&backup, &active)
                };
                validate(from, uid)?;
                crate::maintenance::reject_mounts(from, &[])?;
                safe_fs::rename_new(from, to)?;
                Ok(to.display().to_string())
            }
        }
    }
}

fn real_root(home: &Path, uid: u32) -> io::Result<PathBuf> {
    let mut at = home.to_path_buf();
    guarded_dir(&at, uid, 0o022)?;
    for part in [".local", "share", "steamos-toolbox", "lsfg-native"] {
        at.push(part);
        match fs::DirBuilder::new().mode(0o700).create(&at) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        guarded_dir(&at, uid, if part == "lsfg-native" { 0o077 } else { 0o022 })?;
    }
    Ok(at)
}

fn guarded_dir(path: &Path, uid: u32, mask: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & mask != 0 {
        return Err(io::Error::other(
            "Expected a protected current-user directory, not a symbolic link.",
        ));
    }
    Ok(())
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn cancelled(flag: &AtomicBool) -> io::Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Cancelled before commit.",
        ))
    } else {
        Ok(())
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn download(flag: &AtomicBool) -> io::Result<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(90)))
        .user_agent("SteamOS-Toolbox")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let mut response = agent.get(URL).call().map_err(io::Error::other)?;
    if response.status() != 200 {
        return Err(io::Error::other("Official LSFG-VK archive unavailable."));
    }
    let mut body = response.body_mut().as_reader().take(BYTES + 1);
    let mut out = Vec::new();
    let mut buffer = [0_u8; 32768];
    loop {
        cancelled(flag)?;
        let n = body.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buffer[..n]);
    }
    Ok(out)
}

#[derive(Debug, Serialize, Deserialize)]
struct Receipt {
    source: String,
    archive_sha256: String,
    files: [String; 4],
}

fn read_member(path: &Path, name: &str, uid: u32) -> io::Result<Vec<u8>> {
    let mut at = path.to_path_buf();
    let mut parts = Path::new(name).components().peekable();
    while let Some(Component::Normal(part)) = parts.next() {
        at.push(part);
        if parts.peek().is_some() {
            guarded_dir(&at, uid, 0o022)?;
        }
    }
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(at)?;
    let meta = f.metadata()?;
    if !meta.is_file()
        || meta.uid() != uid
        || meta.nlink() != 1
        || meta.mode() & 0o022 != 0
        || meta.len() > 2 * 1024 * 1024
    {
        return Err(io::Error::other("Unexpected private LSFG-VK file."));
    }
    let mut data = Vec::new();
    f.take(2 * 1024 * 1024 + 1).read_to_end(&mut data)?;
    if data.len() > 2 * 1024 * 1024 {
        return Err(io::Error::other("Oversized LSFG-VK file."));
    }
    Ok(data)
}

fn file_shape(index: usize, bytes: &[u8]) -> bool {
    if index < 2 {
        let (class, machine) = if index == 0 { (2, 62) } else { (1, 3) };
        return bytes.len() >= 64
            && bytes.starts_with(b"\x7fELF")
            && bytes[4] == class
            && bytes[5] == 1
            && u16::from_le_bytes([bytes[16], bytes[17]]) == 3
            && u16::from_le_bytes([bytes[18], bytes[19]]) == machine;
    }
    let Ok(config) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    let (id, library) = if index == 2 {
        (
            "VK_LAYER_LSFGVK_frame_generation",
            "../../../lib/liblsfg-vk-layer.so",
        )
    } else {
        (
            "VK_LAYER_LSFGVK_frame_generation_x86",
            "../../../lib/liblsfg-vk-layer.x86.so",
        )
    };
    let layer = &config["layer"];
    layer["name"] == id
        && layer["library_path"] == library
        && layer["type"] == "GLOBAL"
        && layer["disable_environment"]["DISABLE_LSFGVK"] == "1"
}

fn verify_receipt(path: &Path, uid: u32) -> io::Result<Receipt> {
    guarded_dir(path, uid, 0o077)?;
    let bytes = read_member(path, "receipt.json", uid)?;
    let receipt: Receipt = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if receipt.source != URL || receipt.archive_sha256 != SHA {
        return Err(io::Error::other(
            "The folder is not this verified Toolbox installation.",
        ));
    }
    Ok(receipt)
}

fn validate(path: &Path, uid: u32) -> io::Result<()> {
    let receipt = verify_receipt(path, uid)?;
    for (index, relative) in FILES.iter().enumerate() {
        let bytes = read_member(path, relative, uid)?;
        if digest(&bytes) != receipt.files[index] || !file_shape(index, &bytes) {
            return Err(io::Error::other(
                "A private LSFG-VK file changed; no files were moved.",
            ));
        }
    }
    Ok(())
}

fn stage(root: &Path, dest: &Path, bytes: &[u8], flag: &AtomicBool) -> io::Result<()> {
    if bytes.len() as u64 != BYTES || digest(bytes) != SHA {
        return Err(io::Error::other(
            "Official archive does not match the pinned SHA-256 and size.",
        ));
    }
    stage_verified(root, dest, bytes, flag)
}

fn stage_verified(root: &Path, dest: &Path, bytes: &[u8], flag: &AtomicBool) -> io::Result<()> {
    let stream =
        xz2::stream::Stream::new_stream_decoder(32 * 1024 * 1024, 0).map_err(io::Error::other)?;
    let decoder = xz2::read::XzDecoder::new_stream(bytes, stream);
    let mut archive = tar::Archive::new(decoder.take(32 * 1024 * 1024));
    let work = tempfile::Builder::new()
        .prefix(".pending-")
        .tempdir_in(root)?;
    fs::set_permissions(
        work.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    let mut files: [String; 4] = std::array::from_fn(|_| String::new());
    for (index, item) in archive.entries()?.enumerate() {
        cancelled(flag)?;
        if index >= 100 {
            return Err(io::Error::other("Too many LSFG-VK archive entries."));
        }
        let entry = item?;
        let mut rel = PathBuf::new();
        for part in entry.path()?.components() {
            match part {
                Component::CurDir => {}
                Component::Normal(p) => rel.push(p),
                _ => return Err(io::Error::other("Unsafe LSFG-VK archive path.")),
            }
        }
        let Some(n) = FILES.iter().position(|p| Path::new(p) == rel) else {
            continue;
        };
        if !files[n].is_empty()
            || !entry.header().entry_type().is_file()
            || entry.size() > 2 * 1024 * 1024
        {
            return Err(io::Error::other("Unexpected LSFG-VK library or manifest."));
        }
        let mut member = Vec::new();
        entry.take(2 * 1024 * 1024 + 1).read_to_end(&mut member)?;
        if !file_shape(n, &member) {
            return Err(io::Error::other("Invalid LSFG-VK library or manifest."));
        }
        let path = work.path().join(rel);
        fs::create_dir_all(path.parent().expect("archive member folder"))?;
        write_new(&path, &member)?;
        files[n] = digest(&member);
    }
    if files.iter().any(String::is_empty) {
        return Err(io::Error::other(
            "The archive is missing a required LSFG-VK file.",
        ));
    }
    let receipt = Receipt {
        source: URL.into(),
        archive_sha256: SHA.into(),
        files,
    };
    write_new(
        &work.path().join("receipt.json"),
        &serde_json::to_vec_pretty(&receipt).map_err(io::Error::other)?,
    )?;
    cancelled(flag)?;
    safe_fs::rename_new(work.path(), dest)?;
    Ok(())
}

fn write_new(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(data)?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_digest_denies_modified_archives_before_writes() {
        let root = tempfile::tempdir().unwrap();
        let active = root.path().join("active");
        assert!(
            stage(
                root.path(),
                &active,
                b"not upstream",
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert!(!active.exists());
    }

    #[test]
    fn rejects_nonlocal_manifest_redirection_and_wrong_architecture() {
        let invalid = br#"{"layer":{"name":"VK_LAYER_LSFGVK_frame_generation","library_path":"/tmp/injected.so","type":"GLOBAL","disable_environment":{"DISABLE_LSFGVK":"1"}}}"#;
        assert!(!file_shape(2, invalid));
        let mut elf = [0; 64];
        elf[..4].copy_from_slice(b"\x7fELF");
        elf[4] = 2;
        elf[5] = 1;
        elf[16] = 3;
        elf[18] = 62;
        assert!(file_shape(0, &elf));
        assert!(!file_shape(1, &elf));
    }

    #[test]
    #[ignore = "requires the checked official LSFG-VK archive; does not load the Vulkan layer"]
    fn official_native_archive_stages_only_verified_payload() {
        let bytes = fs::read(env::var_os("TOOLBOX_NATIVE_LSFG_TEST").unwrap()).unwrap();
        let root = tempfile::tempdir().unwrap();
        let active = root.path().join("active");
        stage(root.path(), &active, &bytes, &AtomicBool::new(false)).unwrap();
        validate(&active, unsafe { libc::geteuid() }).unwrap();
        assert!(!active.join("bin").exists());
        let parked = root.path().join("parked");
        safe_fs::rename_new(&active, &parked).unwrap();
        validate(&parked, unsafe { libc::geteuid() }).unwrap();
        fs::write(parked.join(FILES[0]), b"modified").unwrap();
        assert!(validate(&parked, unsafe { libc::geteuid() }).is_err());
    }
}
