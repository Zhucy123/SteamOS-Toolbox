//! Snapshot Clover from a standard mounted VFAT path, never writing boot state.
pub mod firmware;
mod image;
mod image_device;
mod install;
mod live;
mod release;
mod snapshot;
mod vendor_preferences;
mod vendor_tree;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

// Modes offered by the old configuration tool and its device profiles.
// Firmware support cannot be inferred from the device model.
const RESOLUTIONS: [&str; 4] = ["1280x800", "1920x1080", "1920x1200", "2560x1600"];
const STANDARD: [&str; 4] = ["/esp", "/efi", "/boot/efi", "/boot"];
const KEY_FILES: [(&str, u64); 2] = [
    ("CLOVERX64.efi", 32 * 1024 * 1024),
    ("config.plist", 2 * 1024 * 1024),
];
const DRAFTS: &str = ".steamos-toolbox-drafts";
const MOUNTINFO: &str = "/proc/self/mountinfo";

#[derive(Debug)]
pub struct Status {
    pub mount: &'static str,
    pub readable: bool,
    pub config: bool,
    pub settings_writable: bool,
    pub loader: bool,
}

fn mounted_vfat(text: &str, mount: &str) -> bool {
    text.lines().any(|line| {
        let Some((left, right)) = line.split_once(" - ") else {
            return false;
        };
        left.split_ascii_whitespace().nth(4) == Some(mount)
            && right.split_ascii_whitespace().next() == Some("vfat")
        // All four accepted paths are literal ASCII and require no mountinfo unescaping.
    })
}

/// Follow neither case aliases nor symbolic links. On VFAT names are case insensitive,
/// while Linux test directories may contain conflicting aliases.
fn child(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let mut found = None;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
        {
            if found.is_some() || entry.file_type()?.is_symlink() {
                return Err(io::Error::other("Ambiguous or linked Clover entry."));
            }
            found = Some(entry.path());
        }
    }
    found.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("Missing Clover entry: {name}"),
        )
    })
}

fn tree(root: &Path) -> io::Result<PathBuf> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(io::Error::other("Not a real mount directory."));
    }
    let efi = child(root, "EFI")?;
    if !fs::symlink_metadata(&efi)?.is_dir() {
        return Err(io::Error::other("Not a real EFI directory."));
    }
    let clover = child(&efi, "CLOVER")?;
    if !fs::symlink_metadata(&clover)?.is_dir() {
        return Err(io::Error::other("Not a real Clover directory."));
    }
    Ok(clover)
}

fn accepted_mount(text: &str, mount: &'static str) -> io::Result<PathBuf> {
    let path = PathBuf::from(mount);
    if !mounted_vfat(text, mount) || path.canonicalize()? != path {
        return Err(io::Error::other(
            "Not a mounted VFAT filesystem at that exact standard path.",
        ));
    }
    Ok(path)
}

/// Advisory desktop choices only. The confirmed operation reopens the exact
/// mount and repeats its own checks; this list never authorizes a write.
pub struct InstallTarget {
    pub mount: &'static str,
    pub secondary: bool,
    /// Only present for a verified, direct SteamOS boot on this partition.
    pub primary_partition: Option<String>,
}

pub fn install_targets() -> Vec<InstallTarget> {
    STANDARD
        .into_iter()
        .filter_map(|mount| install::target(mount).ok())
        .collect()
}

/// Retain the secondary-only API for callers without a primary-ESP workflow.
pub fn vendor_install_mounts() -> Vec<&'static str> {
    install_targets()
        .into_iter()
        .filter(|target| target.secondary)
        .map(|target| target.mount)
        .collect()
}

pub fn inspect() -> io::Result<Vec<Status>> {
    let text = fs::read_to_string(MOUNTINFO)?;
    let mut result = Vec::new();
    for mount in STANDARD {
        if !mounted_vfat(&text, mount) {
            continue;
        }
        let dir = accepted_mount(&text, mount).and_then(|p| tree(&p));
        result.push(Status {
            mount,
            readable: dir.is_ok(),
            settings_writable: unsafe { libc::geteuid() } != 0
                && dir.as_ref().is_ok_and(|_| live::appears_writable(mount)),
            loader: dir.as_ref().is_ok_and(|p| {
                child(p, KEY_FILES[0].0)
                    .is_ok_and(|f| fs::symlink_metadata(f).is_ok_and(|m| m.is_file()))
            }),
            config: dir.as_ref().is_ok_and(|p| {
                child(p, KEY_FILES[1].0)
                    .is_ok_and(|f| fs::symlink_metadata(f).is_ok_and(|m| m.is_file()))
            }),
        });
    }
    Ok(result)
}

fn plain(path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || m.len() > cap {
        return Err(io::Error::other("Expected a bounded regular Clover file."));
    }
    let mut result = Vec::new();
    f.take(cap + 1).read_to_end(&mut result)?;
    if result.len() as u64 > cap {
        return Err(io::Error::other("Clover file too large."));
    }
    Ok(result)
}

fn content(dir: &Path) -> io::Result<[Vec<u8>; 2]> {
    let [a, b] = KEY_FILES;
    Ok([
        plain(&child(dir, a.0)?, a.1)?,
        plain(&child(dir, b.0)?, b.1)?,
    ])
}

fn file(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    stage.write_all(bytes)?;
    stage.as_file().sync_all()?;
    stage
        .persist_noclobber(dir.join(name))
        .map_err(|e| e.error)?;
    Ok(())
}

fn input_home() -> io::Result<(PathBuf, u32)> {
    let uid = unsafe { libc::geteuid() };
    if uid == 0 {
        return Err(io::Error::other("Run the Toolbox as a regular user."));
    }
    let path = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("Absolute HOME required."))?
        .canonicalize()?;
    Ok((path, uid))
}

fn private(path: &Path, uid: u32, mask: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & mask != 0 {
        return Err(io::Error::other(
            "Expected a real, private user-owned directory.",
        ));
    }
    Ok(())
}

fn drafts(home: &Path, uid: u32) -> io::Result<PathBuf> {
    private(home, uid, 0o022)?;
    let path = home.join(DRAFTS);
    match fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    private(&path, uid, 0o077)?;
    Ok(path)
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Digests {
    files: [String; 2],
}
fn digests(data: &[Vec<u8>; 2]) -> Digests {
    Digests {
        files: data.each_ref().map(|d| format!("{:x}", Sha512::digest(d))),
    }
}

#[cfg(test)]
fn backup_tree(src: &Path, home: &Path, uid: u32) -> io::Result<PathBuf> {
    let data = content(&tree(src)?)?;
    let root = drafts(home, uid)?;
    let tmp = tempfile::Builder::new()
        .prefix("clover-")
        .tempdir_in(root)?;
    let path = tmp.path();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    for ((name, _), bytes) in KEY_FILES.into_iter().zip(&data) {
        file(path, name, bytes)?;
    }
    let manifest = serde_json::to_vec(&digests(&data)).map_err(io::Error::other)?;
    file(path, "checks.json", &manifest)?;
    Ok(tmp.keep())
}

fn rehearse_copy(source: &Path, home: &Path, uid: u32) -> io::Result<PathBuf> {
    private(source, uid, 0o077)?;
    if is_full_snapshot(source)? {
        return snapshot::rehearse(source, home, uid);
    }
    let expected = serde_json::from_slice::<Digests>(&plain(&source.join("checks.json"), 4096)?)
        .map_err(io::Error::other)?;
    let data = content(source)?;
    if digests(&data) != expected {
        return Err(io::Error::other("Clover backup hash mismatch."));
    }
    let root = drafts(home, uid)?;
    let tmp = tempfile::Builder::new()
        .prefix("clover-rehearsal-")
        .tempdir_in(root)?;
    let path = tmp.path();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    for ((name, _), bytes) in KEY_FILES.into_iter().zip(&data) {
        file(path, name, bytes)?;
    }
    if digests(&content(path)?) != expected {
        return Err(io::Error::other("Rehearsal did not match the backup."));
    }
    Ok(tmp.keep())
}

fn is_full_snapshot(source: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(source.join(snapshot::MANIFEST)) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            match fs::symlink_metadata(source.join("CLOVER")) {
                Ok(_) => Err(io::Error::other("Missing Clover snapshot manifest.")),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e),
            }
        }
        Err(e) => Err(e),
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    source: Source,
    timeout: Option<u8>,
    volume: Option<String>,
    theme: Option<String>,
    resolution: Option<String>,
}

#[derive(Clone, Debug)]
enum Source {
    Mount(&'static str),
    Backup(String),
}

fn backup_id(target: &str) -> Result<String, &'static str> {
    let suffix = target
        .strip_prefix("clover-")
        .ok_or("Use a clover- backup folder name.")?;
    if !(5..=24).contains(&suffix.len()) || !suffix.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err("Use a clover- backup folder name, not a path.");
    }
    Ok(target.to_owned())
}

fn verified_backup_config(id: &str, home: &Path, uid: u32) -> io::Result<Vec<u8>> {
    let folder = drafts(home, uid)?.join(id);
    private(&folder, uid, 0o077)?;
    if is_full_snapshot(&folder)? {
        return snapshot::config(&folder);
    }
    let expected = serde_json::from_slice::<Digests>(&plain(&folder.join("checks.json"), 4096)?)
        .map_err(io::Error::other)?;
    let data = content(&folder)?;
    if digests(&data) != expected {
        return Err(io::Error::other("Clover backup hash mismatch."));
    }
    let [_, config] = data;
    Ok(config)
}

impl Settings {
    fn parse(target: &str) -> Result<Self, &'static str> {
        let fields = target.split('|').map(str::trim).collect::<Vec<_>>();
        let [source, timeout, volume, theme, tail @ ..] = fields.as_slice() else {
            return Err("Use SOURCE|TIMEOUT|DEFAULT_VOLUME|THEME[|RESOLUTION].");
        };
        let resolution = match tail {
            [] => "-",
            [mode] => *mode,
            _ => return Err("Expected a single resolution."),
        };
        let resolution = match resolution {
            "-" => None,
            mode if RESOLUTIONS.contains(&mode) => Some(mode.to_owned()),
            _ => return Err("Choose 1280x800, 1920x1080, 1920x1200, 2560x1600 or -."),
        };
        let source = match STANDARD.into_iter().find(|p| p == source) {
            Some(path) => Source::Mount(path),
            None => Source::Backup(backup_id(source)?),
        };
        let timeout = if *timeout == "-" {
            None
        } else {
            Some(
                timeout
                    .parse::<u8>()
                    .ok()
                    .filter(|n| (1..=120).contains(n))
                    .ok_or("Timeout must be 1–120 seconds or - to leave it unchanged.")?,
            )
        };
        let clean = |value: &str, cap: usize, theme: bool| {
            if value == "-" {
                return Ok(None);
            }
            if value.is_empty()
                || value.chars().count() > cap
                || value.chars().any(|c| {
                    c.is_control()
                        || (theme && !c.is_ascii_alphanumeric() && !matches!(c, ' ' | '-' | '_'))
                })
            {
                return Err("Invalid default volume or theme name.");
            }
            Ok(Some(value.to_owned()))
        };
        let volume = clean(volume, 128, false)?;
        let theme = clean(theme, 48, true)?;
        if timeout.is_none() && volume.is_none() && theme.is_none() && resolution.is_none() {
            return Err("Set at least one value.");
        }
        Ok(Self {
            source,
            timeout,
            volume,
            theme,
            resolution,
        })
    }

    fn export(&self, home: &Path, uid: u32) -> io::Result<PathBuf> {
        let bytes = match &self.source {
            Source::Mount(mount) => {
                let path = accepted_mount(&fs::read_to_string(MOUNTINFO)?, mount)?;
                let dir = tree(&path)?;
                plain(&child(&dir, KEY_FILES[1].0)?, KEY_FILES[1].1)?
            }
            Source::Backup(id) => verified_backup_config(id, home, uid)?,
        };
        self.export_from(&bytes, home, uid)
    }

    fn export_from(&self, bytes: &[u8], home: &Path, uid: u32) -> io::Result<PathBuf> {
        use plist::{Dictionary, Value};
        fn section<'a>(tree: &'a mut Dictionary, key: &str) -> io::Result<&'a mut Dictionary> {
            if !tree.contains_key(key) {
                tree.insert(key.into(), Value::Dictionary(Dictionary::new()));
            }
            tree.get_mut(key)
                .and_then(Value::as_dictionary_mut)
                .ok_or_else(|| {
                    io::Error::other(format!("Clover {key} section is not a dictionary."))
                })
        }
        // Clover's config is XML. Limit complex trees and refuse internal DTDs before parsing.
        let xml = std::str::from_utf8(bytes).map_err(io::Error::other)?;
        if xml.matches("<dict").count() + xml.matches("<array").count() > 128
            || xml.contains("<!ENTITY")
            || xml.contains("<![")
        {
            return Err(io::Error::other(
                "Unsupported or excessively complex Clover XML.",
            ));
        }
        let mut value = Value::from_reader_xml(bytes).map_err(io::Error::other)?;
        let root = value
            .as_dictionary_mut()
            .ok_or_else(|| io::Error::other("Clover config is not a dictionary."))?;
        if self.timeout.is_some() || self.volume.is_some() {
            let boot = section(root, "Boot")?;
            if let Some(seconds) = self.timeout {
                boot.insert("Timeout".into(), Value::Integer(i64::from(seconds).into()));
            }
            if let Some(volume) = &self.volume {
                boot.insert("DefaultVolume".into(), Value::String(volume.clone()));
            }
        }
        if let Some(theme) = &self.theme {
            section(root, "GUI")?.insert("Theme".into(), Value::String(theme.clone()));
        }
        if let Some(mode) = &self.resolution {
            section(root, "GUI")?.insert("ScreenResolution".into(), Value::String(mode.clone()));
        }
        let mut out = Vec::new();
        value.to_writer_xml(&mut out).map_err(io::Error::other)?;
        if Value::from_reader_xml(out.as_slice()).map_err(io::Error::other)? != value {
            return Err(io::Error::other(
                "Could not round-trip the edited Clover XML.",
            ));
        }
        let container = drafts(home, uid)?;
        let work = tempfile::Builder::new()
            .prefix("clover-settings-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&container)?;
        file(work.path(), "original-config.plist", bytes)?;
        file(work.path(), "config.plist", &out)?;
        let hashes = serde_json::json!({
            "original_sha512": format!("{:x}", Sha512::digest(bytes)),
            "draft_sha512": format!("{:x}", Sha512::digest(&out))
        });
        file(
            work.path(),
            "checks.json",
            &serde_json::to_vec_pretty(&hashes).map_err(io::Error::other)?,
        )?;
        Ok(work.keep())
    }
}

#[derive(Clone, Debug)]
pub enum Request {
    Backup(&'static str),
    Rehearse(String),
    EspBackup(&'static str),
    EspRehearse(String),
    EspVerify(&'static str, String),
    Settings(Settings),
    Live(live::Change),
    Release(release::Release),
    VendorTree(PathBuf, bool),
    VendorMigration(PathBuf, String, bool),
    Install(install::Operation),
    Image(image::Image),
}

impl Request {
    fn standard(mount: &str) -> Result<&'static str, &'static str> {
        STANDARD
            .into_iter()
            .find(|&p| p == mount)
            .ok_or("Use a standard mounted path: /esp, /efi, /boot/efi or /boot.")
    }

    fn esp_id(id: &str) -> Result<String, &'static str> {
        id.strip_prefix("esp-files-")
            .filter(|s| (5..=24).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric()))
            .map(|_| id.to_owned())
            .ok_or("Enter the local esp-files- backup folder name, not a path.")
    }

    pub fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        match op {
            "clover-install-new"
            | "clover-vendor-install-new"
            | "clover-vendor-install-park"
            | "clover-restore-missing"
            | "clover-restore-park"
            | "clover-install-rollback"
            | "clover-primary-reinstall"
            | "clover-primary-rollback"
            | "clover-tree-replace"
            | "clover-tree-rollback"
            | "clover-tree-recover"
            | "clover-loader-update"
            | "clover-loader-rollback" => install::Operation::parse(op, target).map(Self::Install),
            "esp-image-capture" | "esp-image-import" | "esp-image-verify"
            | "esp-image-rehearse" => image::Image::parse(op, target).map(Self::Image),
            "clover-upstream-stage" | "clover-upstream-candidate" => vendor_tree::parse(target)
                .map(|path| Self::VendorTree(path, op.ends_with("-candidate"))),
            "clover-upstream-migrate" | "clover-upstream-migrate-display" => {
                let (archive, id) = target
                    .split_once('|')
                    .ok_or("Use absolute CloverV2-5176.zip|clover-BACKUP.")?;
                Ok(Self::VendorMigration(
                    vendor_tree::parse(archive)?,
                    backup_id(id)?,
                    op.ends_with("-display"),
                ))
            }
            "clover-backup" => Self::standard(target).map(Self::Backup),
            "clover-release-stage" | "clover-release-verify" | "clover-release-rehearse" => {
                release::Release::parse(op, target).map(Self::Release)
            }
            "clover-esp-backup" => Self::standard(target).map(Self::EspBackup),
            "clover-esp-rehearse" => Self::esp_id(target).map(Self::EspRehearse),
            "clover-esp-verify" => {
                let (mount, id) = target
                    .split_once('|')
                    .ok_or("Use /esp|esp-files-BACKUPID.")?;
                Ok(Self::EspVerify(Self::standard(mount)?, Self::esp_id(id)?))
            }
            "clover-rehearse" => backup_id(target).map(Self::Rehearse),
            "clover-settings-apply" | "clover-settings-rollback" => {
                live::Change::parse(target, op.ends_with("-rollback")).map(Self::Live)
            }
            "clover-settings-draft" => Settings::parse(target).map(Self::Settings),
            _ => Err("Unknown Clover operation."),
        }
    }

    pub fn describe(&self, en: bool) -> String {
        match (self, en) {
            (Self::EspBackup(m), true) => format!(
                "Read and back up all accessible files and empty directories from the verified VFAT root {m}. The entire file tree must verify. Does not write EFI, back up raw sectors, or save firmware settings."
            ),
            (Self::EspBackup(m), false) => format!(
                "从 {m} 备份 EFI 分区中的所有文件和空目录，并校验全部内容。不写入 EFI，不备份固件设置。"
            ),
            (Self::EspRehearse(id), true) => format!(
                "Verify {id} and reconstruct the whole ESP file tree in a new private folder. Does not write into a mounted ESP."
            ),
            (Self::EspRehearse(id), false) => {
                format!("校验 {id} 并恢复所有文件到新的私有演练目录。不写入 EFI。")
            }
            (Self::EspVerify(m, id), true) => format!(
                "Compare all files and directories at {m} with the saved tree in {id}. Reports differences without writing or changing boot configuration."
            ),
            (Self::EspVerify(m, id), false) => {
                format!("校验 {m} 的全部文件和目录是否与 {id} 一致。不写入 EFI 或修改启动设置。")
            }
            (Self::Image(operation), en) => operation.describe(en),
            (Self::Install(operation), en) => operation.describe(en),
            (Self::VendorTree(_, false), true) => "Verify the official Clover 5176 ZIP and stage selected x86-64 UEFI files in a private folder. Does not install Clover or write EFI.".into(),
            (Self::VendorTree(_, false), false) => "校验 Clover 5176 官方 ZIP，并在私有目录准备 x86-64 UEFI 文件。不安装 Clover，不写入 EFI。".into(),
            (Self::VendorTree(_, true), true) => "Prepare an exact official Clover 5176 UEFI replacement candidate with a new menu-only configuration. Does not copy old settings or write an EFI partition.".into(),
            (Self::VendorTree(_, true), false) => "准备官方 Clover 5176 UEFI 替换候选，使用全新的手动启动菜单配置。不复制旧设置，不写入 EFI 分区。".into(),
            (Self::VendorMigration(_, id, true),true)=>format!("Create a private Clover 5176 candidate with the menu preferences and display resolution from {id}. Use only with matching firmware display support. No automatic boot or EFI writes."),
            (Self::VendorMigration(_, id, true),false)=>format!("从 {id} 迁移菜单偏好和原分辨率到私有 Clover 5176 候选。请先确认固件支持原显示模式。不自动启动，不写 EFI。"),
            (Self::VendorMigration(_, id, false), true) => format!("Build a private official 5176 candidate with only the shipped theme and safe default volume from {id}; automatic boot remains off. No existing files, EFI partition or firmware are modified."),
            (Self::VendorMigration(_, id, false), false) => format!("从 {id} 只迁移官方包内主题和可识别的默认卷，生成私有 Clover 5176 替换候选；自动启动保持关闭。不写 EFI、固件或既有文件。"),
            (Self::Release(release), en) => release.describe(en),
            (Self::Live(change), en) => change.describe(en),
            (Self::Settings(config), true) => format!(
                "Export a private Clover XML settings draft and verified original. Timeout: {:?}, default volume: {:?}, theme: {:?}, resolution: {}. Unspecified values are unchanged. Does not modify EFI or the next boot.",
                config.timeout, config.volume, config.theme, config.resolution.as_deref().unwrap_or("-")
            ),
            (Self::Settings(config), false) => format!(
                "导出 Clover 配置草稿和经校验的原始文件。超时：{:?}，默认卷：{:?}，主题：{:?}，分辨率：{}。未填写项保持不变，不写 EFI 或修改下次启动。",
                config.timeout, config.volume, config.theme, config.resolution.as_deref().unwrap_or("-")
            ),
            (Self::Backup(m), true) => format!(
                "Copy the Clover directory from the mounted VFAT filesystem at {m}, with SHA-512 checks. Does not copy other bootloaders or firmware settings."
            ),
            (Self::Backup(m), false) => format!(
                "从 {m} 已挂载的 VFAT 备份 Clover 目录并校验。不备份其他引导程序或固件设置。"
            ),
            (Self::Rehearse(id), true) => format!(
                "Verify {id} and reconstruct its files in a new private rehearsal directory. Does not write to EFI or NVRAM."
            ),
            (Self::Rehearse(id), false) => {
                format!("校验 {id} 并把备份文件恢复到新的私有演练目录。不写入 EFI 或 NVRAM。")
            }
        }
    }

    pub fn execute(&self) -> io::Result<PathBuf> {
        let (home, uid) = input_home()?;
        match self {
            Self::Backup(m) => {
                let path = accepted_mount(&fs::read_to_string(MOUNTINFO)?, m)?;
                snapshot::backup(&path, &home, uid)
            }
            Self::EspBackup(m) => {
                let path = accepted_mount(&fs::read_to_string(MOUNTINFO)?, m)?;
                snapshot::esp_backup(&path, &home, uid)
            }
            Self::EspRehearse(id) => {
                snapshot::esp_rehearse(&drafts(&home, uid)?.join(id), &home, uid)
            }
            Self::EspVerify(m, id) => {
                let path = accepted_mount(&fs::read_to_string(MOUNTINFO)?, m)?;
                snapshot::esp_verify(&path, &drafts(&home, uid)?.join(id), uid)
            }
            Self::Settings(settings) => settings.export(&home, uid),
            Self::Live(change) => change.run(&home, uid),
            Self::VendorTree(path, candidate) => {
                vendor_tree::stage(path, &home, uid, *candidate, None)
            }
            Self::VendorMigration(path, id, display) => {
                let old = verified_backup_config(id, &home, uid)?;
                let prefs = if *display {
                    vendor_preferences::Preferences::with_display(&old)?
                } else {
                    vendor_preferences::Preferences::read(&old)?
                };
                vendor_tree::stage(path, &home, uid, true, Some(&prefs))
            }
            Self::Release(release) => release.run(&home, uid),
            Self::Image(operation) => operation.run(&home, uid),
            Self::Install(operation) => operation.run(&home, uid),
            Self::Rehearse(id) => rehearse_copy(&drafts(&home, uid)?.join(id), &home, uid),
        }
    }
}

/// Stash Decky settings and runtime data only, never loaders, services or plugins.
pub fn decky_state_snapshot(receipt: Option<&str>) -> io::Result<PathBuf> {
    let (home, uid) = input_home()?;
    match receipt {
        None => snapshot::decky_backup(&home, uid),
        Some(id) => {
            if !valid_decky_state_id(id) {
                return Err(io::Error::other(
                    "Use the exact decky-state-ID directory name.",
                ));
            }
            snapshot::decky_rehearse(id, &home, uid)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeckyMove {
    Restore,
    Park,
    Reapply,
}

pub fn decky_state_restore(id: &str, group: &str, op: DeckyMove) -> io::Result<PathBuf> {
    let (home, uid) = input_home()?;
    if !valid_decky_state_id(id) {
        return Err(io::Error::other(
            "Use the exact decky-state-ID directory name.",
        ));
    }
    crate::decky_service::state_migration_ready(&home, uid)?;
    let _lock = crate::decky_service::migration_lock(&home, uid)?;
    snapshot::decky_restore(id, group, &home, uid, op, || {
        crate::decky_service::state_migration_ready(&home, uid)
    })
}

#[cfg(test)]
pub(crate) fn exercise_decky_data(home: &Path, uid: u32, ready: impl Fn() -> io::Result<()>) {
    let base = home.join("homebrew");
    let groups = ["settings", "data"];
    for group in groups {
        fs::create_dir(base.join(group)).unwrap();
        fs::write(base.join(group).join("keep"), group).unwrap();
    }
    let backup = snapshot::decky_backup(home, uid).unwrap();
    let id = backup.file_name().unwrap().to_str().unwrap();
    snapshot::decky_rehearse(id, home, uid).unwrap();
    for group in groups {
        let original = home.join(group);
        let live = base.join(group);
        fs::rename(&live, &original).unwrap();
        for op in [
            DeckyMove::Restore,
            DeckyMove::Park,
            DeckyMove::Reapply,
            DeckyMove::Park,
        ] {
            let moved = snapshot::decky_restore(id, group, home, uid, op, &ready).unwrap();
            assert_eq!(fs::read_to_string(moved.join("keep")).unwrap(), group);
        }
        fs::rename(original, live).unwrap();
    }
}

pub fn valid_decky_state_id(id: &str) -> bool {
    id.strip_prefix("decky-state-").is_some_and(|tail| {
        (5..=24).contains(&tail.len()) && tail.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn drafts_three_settings_without_changing_unrelated_fields() {
        use plist::Value;
        let home = tempfile::tempdir().unwrap();
        let config = b"<plist version=\"1.0\"><dict><key>Boot</key><dict><key>CustomLogo</key><true/></dict><key>GUI</key><dict><key>TextOnly</key><false/></dict><key>KeepMe</key><integer>5</integer></dict></plist>";
        let settings = Settings::parse("/esp|12|Windows & SteamOS|Classic").unwrap();
        let path = settings
            .export_from(config, home.path(), unsafe { libc::geteuid() })
            .unwrap();
        assert_eq!(fs::symlink_metadata(&path).unwrap().mode() & 0o777, 0o700);
        assert_eq!(
            fs::read(path.join("original-config.plist")).unwrap(),
            config
        );
        let out = Value::from_file(path.join("config.plist")).unwrap();
        let root = out.as_dictionary().unwrap();
        let boot = root["Boot"].as_dictionary().unwrap();
        assert_eq!(boot["Timeout"].as_signed_integer(), Some(12));
        assert_eq!(boot["DefaultVolume"].as_string(), Some("Windows & SteamOS"));
        assert_eq!(boot["CustomLogo"].as_boolean(), Some(true));
        assert_eq!(
            root["GUI"].as_dictionary().unwrap()["Theme"].as_string(),
            Some("Classic")
        );
        assert_eq!(root["KeepMe"].as_signed_integer(), Some(5));
        assert!(Settings::parse("/esp|0|-|-").is_err());
        assert!(Settings::parse("/esp|-|-|../evil").is_err());
        assert!(Settings::parse("/tmp/esp|5|-|-").is_err());
    }

    #[test]
    fn mounted_windows_probe_rejects_plain_files_and_linked_boot_paths() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("efi/Microsoft/boot");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bootMGFW.efi");
        fs::write(&file, b"not an EFI image").unwrap();
        assert!(!windows_loader_at(root.path()));
        let mut content = [0_u8; 160];
        content[..2].copy_from_slice(b"MZ");
        content[60] = 64;
        content[64..68].copy_from_slice(b"PE\0\0");
        content[88..90].copy_from_slice(&0x20bu16.to_le_bytes());
        content[156] = 10;
        fs::write(&file, content).unwrap();
        assert!(windows_loader_at(root.path()));
        let moved = dir.join("external.efi");
        fs::rename(&file, &moved).unwrap();
        symlink(&moved, &file).unwrap();
        assert!(!windows_loader_at(root.path()));
    }

    #[test]
    fn mount_type_and_path_are_exact_and_arbitrary_paths_rejected() {
        let text = "2 1 7:1 / /esp rw - vfat /dev/a rw\n3 1 7:2 / /efi rw - ext4 /dev/b rw\n";
        assert!(mounted_vfat(text, "/esp"));
        assert!(!mounted_vfat(text, "/efi"));
        assert!(!mounted_vfat(text, "/es"));
        assert!(Request::parse("clover-backup", "/tmp/x").is_err());
        assert!(Request::parse("clover-rehearse", "clover-../x").is_err());
    }

    #[test]
    fn backup_and_rehearsal_preserve_bytes_and_refuse_tamper_or_links() {
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("efi/clover");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("cloverx64.efi"), b"MZ\0demo").unwrap();
        fs::write(path.join("config.plist"), b"<plist/>").unwrap();
        let home = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let backup = backup_tree(source.path(), home.path(), uid).unwrap();
        let rest = rehearse_copy(&backup, home.path(), uid).unwrap();
        assert_eq!(fs::read(rest.join("CLOVERX64.efi")).unwrap(), b"MZ\0demo");
        assert_eq!(fs::read(rest.join("config.plist")).unwrap(), b"<plist/>");
        fs::write(backup.join("config.plist"), b"<edited/>").unwrap();
        assert!(rehearse_copy(&backup, home.path(), uid).is_err());
        fs::remove_file(path.join("config.plist")).unwrap();
        symlink(rest.join("config.plist"), path.join("config.plist")).unwrap();
        assert!(backup_tree(source.path(), home.path(), uid).is_err());
    }
}

fn windows_loader_at(root: &Path) -> bool {
    child(root, "EFI")
        .ok()
        .and_then(|p| child(&p, "Microsoft").ok())
        .and_then(|p| child(&p, "Boot").ok())
        .and_then(|p| child(&p, "bootmgfw.efi").ok())
        .is_some_and(|p| crate::dualboot::looks_like_efi(&p))
}

pub(crate) fn windows_loader_mounted() -> io::Result<bool> {
    let text = fs::read_to_string(MOUNTINFO)?;
    Ok(STANDARD
        .into_iter()
        .any(|mount| accepted_mount(&text, mount).is_ok_and(|p| windows_loader_at(&p))))
}
